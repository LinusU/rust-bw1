//! `--play-campaign`: plays the original campaign in a window.
//!
//! The challenge scripts run in [`Campaign`]; this module draws its world
//! with the land renderer and turns mouse and keyboard input into the
//! player actions the scripts watch for.

use std::{
    collections::HashMap,
    io,
    path::{Path, PathBuf},
};

use bevy::{
    asset::RenderAssetUsages,
    core_pipeline::tonemapping::Tonemapping,
    input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll},
    light::NotShadowReceiver,
    mesh::skinning::SkinnedMeshInverseBindposes,
    prelude::*,
    render::{
        render_resource::{Extent3d, TextureDimension, TextureFormat},
        view::DebandDither,
    },
    window::PrimaryWindow,
};

use super::{
    creature::ACTION,
    hand_demo::HandDemo,
    runner::{Campaign, land_script},
    world::{FIGHT_HEALTH, INTERACTION, ObjectType, World as ScriptWorld, fight},
};
use crate::{
    game_font::{GameFonts, GameText, GameTextPlugin, Voice},
    land_environment::{LandEnvironmentPlugin, LandSurface, SceneClock, Sky, SkyMood},
    land_props::{
        AnimalAnimationPlugin, CreatureActivity, CreatureAnimationPlugin, Crop, Doing,
        FootprintPlugin, Glow, Grasp, Ground, LandProps, LayeredAnimationPlugin, LayeredRig, Look,
        ModelAssets, ModelLibrary, PropOrigin, VillagerAnimationPlugin, VillagerPlayback,
    },
    land_view::{spawn_terrain, world_position},
    land_villages::VillagerMotion,
    spell_effects::read_texture,
};

mod advisor_view;
mod effect_view;
mod movie_view;
mod temple_map;
mod vortex_view;

/// The running campaign, owned by the Bevy app.
#[derive(Resource)]
struct Game {
    campaign: Campaign,
    /// The land the view currently shows.
    shown_land: String,
    install: PathBuf,
    paused: bool,
    /// Where Cmd+S saves and Cmd+O loads.
    quicksave: Option<PathBuf>,
    /// A message for the status line, and until when it shows in real
    /// seconds.
    notice: Option<(String, f64)>,
}

/// How the campaign window starts.
pub enum Start {
    /// A new game on a land from 1 to 5.
    Land(u32),
    /// The game saved at a path.
    Saved(PathBuf),
}

/// Something that belongs to the current land and goes when it changes.
#[derive(Component)]
struct LandEntity;

/// A rendered entity that mirrors a script object.
#[derive(Component)]
struct ScriptLink {
    id: u32,
    base: Transform,
    base_angle: f32,
    /// The object's scale when `base` was taken.
    base_scale: f32,
}

/// Rendered entities by script object.
#[derive(Resource, Default)]
struct Visuals {
    by_object: HashMap<u32, Entity>,
    /// Whether props have been matched to script objects yet.
    linked: bool,
}

#[derive(Component)]
struct HandMarker;

#[derive(Component)]
struct DialogueBox;

/// A subtitle: 0 is the line being spoken, then the ones before it.
#[derive(Component)]
struct DialogueLine(usize);

#[derive(Component)]
struct ContinuePrompt;

/// The mouse pictured beside the prompt to continue.
#[derive(Component)]
struct ContinueMouse;

/// Whether F1 has asked for the controls and the state of the land.
#[derive(Resource, Default)]
struct Help(bool);

#[derive(Component)]
struct Caption;

#[derive(Component)]
struct StatusLine;

#[derive(Component)]
struct Widescreen;

#[derive(Component)]
struct FadeCurtain;

#[derive(Component)]
struct TempleOverlay;

/// `--capture-campaign`: a picture of the campaign after the stand-in
/// player has played it for a while.
pub struct CaptureRequest {
    pub seconds: f64,
    pub output: PathBuf,
}

#[derive(Resource)]
struct Capture {
    output: PathBuf,
    target: Handle<Image>,
    frames: u32,
}

pub fn run(
    install: &Path,
    start: Start,
    capture: Option<CaptureRequest>,
) -> Result<std::process::ExitCode, Box<dyn std::error::Error>> {
    let install = install.canonicalize()?;
    let mut campaign = match &start {
        Start::Land(land) => Campaign::starting_at(&install, *land)?,
        Start::Saved(path) => Campaign::load(&install, path)
            .map_err(|error| format!("{}: {error}", path.display()))?,
    };
    let capture_mode = capture.is_some();
    let mut app = App::new();
    if let Some(request) = capture {
        if request.output.starts_with(&install) || request.output.exists() {
            return Err("choose a new PNG path outside the installation".into());
        }
        let mut player = super::autoplay::Autoplayer::new();
        campaign.host.record_polls = true;
        while campaign.vm.time() < request.seconds && !campaign.finished() {
            campaign.autoplay_step(&mut player)?;
        }
        app.add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: None,
                    exit_condition: bevy::window::ExitCondition::DontExit,
                    ..default()
                })
                .disable::<bevy::winit::WinitPlugin>(),
        )
        .add_plugins(bevy::app::ScheduleRunnerPlugin::run_loop(
            std::time::Duration::from_millis(16),
        ))
        .insert_resource(PendingCapture(request.output))
        .add_systems(Update, capture_frame);
    } else {
        app.add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "Black & White — Campaign".into(),
                resolution: (1280, 800).into(),
                ..default()
            }),
            ..default()
        }));
    }
    let effects = effect_view::EffectView::new(&install);
    match GameFonts::read(&install) {
        Ok(fonts) => {
            app.insert_resource(fonts);
        }
        Err(error) => eprintln!("Fonts unavailable: {error}"),
    }
    match Sky::read(&install) {
        Ok(sky) => {
            app.insert_resource(sky);
        }
        Err(error) => eprintln!("Sky unavailable: {error}"),
    }
    app.insert_resource(SceneClock::interactive())
        .insert_resource(effects)
        .insert_resource(movie_view::MovieView::new(&install))
        .insert_resource(VillagerPlayback::interactive())
        .insert_resource(Game {
            campaign,
            shown_land: String::new(),
            install,
            paused: capture_mode,
            quicksave: match start {
                Start::Saved(path) => Some(path),
                Start::Land(_) => super::save::quicksave_path(),
            },
            notice: None,
        })
        .init_resource::<Visuals>()
        .init_resource::<Help>()
        .add_plugins((
            LandEnvironmentPlugin,
            VillagerAnimationPlugin,
            AnimalAnimationPlugin,
            FootprintPlugin,
            CreatureAnimationPlugin,
            LayeredAnimationPlugin,
            GameTextPlugin,
        ))
        .add_systems(Startup, (setup_view, setup_ui, load_land).chain())
        .add_systems(
            Update,
            (
                load_land,
                link_props,
                player_camera,
                player_hand,
                save_and_load,
                movie_view::show_movie,
                advance_scripts,
                sync_objects,
                drive_creatures,
                sync_camera,
                advisor_view::show_advisors,
                temple_view,
                effect_view::draw_effects,
                effect_view::tint_models,
                (vortex_view::draw_vortices, grow_fields, follow_hour),
                temple_map::show_temple_map,
                draw_ui,
                draw_subtitles,
                draw_captions,
            )
                .chain(),
        );
    Ok(std::process::Termination::report(app.run()))
}

#[derive(Resource)]
struct PendingCapture(PathBuf);

fn setup_view(
    mut commands: Commands,
    game: Res<Game>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut inverse_binds: ResMut<Assets<SkinnedMeshInverseBindposes>>,
    pending: Option<Res<PendingCapture>>,
) {
    let mut library = match ModelLibrary::read(&game.install) {
        Ok(library) => Some(library),
        Err(error) => {
            eprintln!("Original models unavailable: {error}");
            None
        }
    };
    let mut assets = ModelAssets {
        meshes: &mut meshes,
        materials: &mut materials,
        images: &mut images,
        inverse_binds: &mut inverse_binds,
    };
    let hand = library
        .as_mut()
        .and_then(|library| {
            library.spawn(Look::Hand, Transform::default(), &mut commands, &mut assets)
        })
        .unwrap_or_else(|| {
            commands
                .spawn((Transform::default(), Visibility::default()))
                .id()
        });
    commands
        .entity(hand)
        .insert((Visibility::Hidden, HandMarker));
    if let Some(library) = library {
        commands.insert_resource(library);
    }
    let target = match pending {
        Some(pending) => {
            let image = images.add(Image::new_target_texture(
                1280,
                800,
                bevy::render::render_resource::TextureFormat::Rgba8UnormSrgb,
                None,
            ));
            commands.insert_resource(Capture {
                output: pending.0.clone(),
                target: image.clone(),
                frames: 0,
            });
            bevy::camera::RenderTarget::Image(image.into())
        }
        None => bevy::camera::RenderTarget::default(),
    };
    commands.spawn((
        Camera3d::default(),
        IsDefaultUiCamera,
        target,
        Projection::Perspective(PerspectiveProjection {
            fov: LENS,
            near: 0.25,
            far: 14_000.0,
            ..default()
        }),
        Tonemapping::None,
        DebandDither::Disabled,
        crate::land_environment::haze(),
        Transform::from_xyz(1500.0, 200.0, -2000.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
}

fn setup_ui(mut commands: Commands, game: Res<Game>, mut images: ResMut<Assets<Image>>) {
    let mouse = mouse_picture(&game.install)
        .map(|image| images.add(image))
        .inspect_err(|error| eprintln!("No mouse picture: {error}"))
        .ok();
    // Widescreen bars for cut scenes.
    for top in [true, false] {
        let mut node = Node {
            position_type: PositionType::Absolute,
            left: px(0),
            right: px(0),
            height: percent(11),
            ..default()
        };
        if top {
            node.top = px(0);
        } else {
            node.bottom = px(0);
        }
        commands.spawn((
            node,
            BackgroundColor(Color::BLACK),
            Visibility::Hidden,
            Widescreen,
        ));
    }
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: px(0),
            right: px(0),
            top: px(0),
            bottom: px(0),
            ..default()
        },
        BackgroundColor(Color::NONE),
        FadeCurtain,
    ));
    // Subtitles on a dim band across the foot of the picture, just above
    // where the lower widescreen bar comes.
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: px(0),
                right: px(0),
                bottom: percent(12.5),
                // The original's band keeps its height however much is said.
                min_height: percent(12.7),
                padding: UiRect::axes(px(18), px(6)),
                justify_content: JustifyContent::Center,
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.55)),
            Visibility::Hidden,
            DialogueBox,
        ))
        .with_children(|panel| {
            for age in 0..SUBTITLES {
                panel.spawn((Node::default(), DialogueLine(age)));
            }
            panel
                .spawn(Node {
                    position_type: PositionType::Absolute,
                    right: px(6),
                    bottom: px(0),
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|row| {
                    row.spawn((Node::default(), ContinuePrompt));
                    if let Some(mouse) = mouse {
                        row.spawn((
                            Node {
                                width: vh(4.1),
                                height: vh(4.1),
                                ..default()
                            },
                            ImageNode::new(mouse),
                            Visibility::Hidden,
                            ContinueMouse,
                        ));
                    }
                });
        });
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: px(0),
            right: px(0),
            top: px(0),
            bottom: px(0),
            ..default()
        },
        Caption,
    ));
    commands.spawn((
        Text::new(""),
        TextFont::from_font_size(13.0),
        TextColor(Color::srgba(1.0, 1.0, 1.0, 0.85)),
        Node {
            position_type: PositionType::Absolute,
            top: px(10),
            left: px(12),
            ..default()
        },
        StatusLine,
    ));
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: px(0),
                right: px(0),
                bottom: px(10),
                justify_content: JustifyContent::Center,
                ..default()
            },
            Visibility::Hidden,
            TempleOverlay,
        ))
        .with_children(|overlay| {
            overlay.spawn((
                Node::default(),
                GameText {
                    text: "Esc: back to the land".to_owned(),
                    height: 22.0,
                    wrap: 600.0,
                    colour: Color::srgb(1.0, 0.86, 0.55),
                    voice: Voice::Plain,
                },
            ));
        });
}

/// Builds the land the scripts are on whenever it changes.
#[allow(clippy::too_many_arguments)]
fn load_land(
    mut commands: Commands,
    mut game: ResMut<Game>,
    mut visuals: ResMut<Visuals>,
    old: Query<Entity, Or<(With<LandEntity>, With<PropOrigin>)>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut surfaces: ResMut<Assets<LandSurface>>,
    mut images: ResMut<Assets<Image>>,
    mut inverse_binds: ResMut<Assets<SkinnedMeshInverseBindposes>>,
    clock: Res<SceneClock>,
) {
    let land = game.campaign.world().land_name.clone();
    if land == game.shown_land {
        return;
    }
    let Some(landscape) = game.campaign.world().landscape.clone() else {
        return;
    };
    for entity in &old {
        commands.entity(entity).despawn();
    }
    visuals.by_object.clear();
    visuals.linked = false;
    commands.insert_resource(Ground(landscape.clone()));
    for entity in spawn_terrain(
        &mut commands,
        &landscape,
        &mut meshes,
        &mut surfaces,
        &mut images,
        &clock,
        false,
    ) {
        commands.entity(entity).insert(LandEntity);
    }
    match land_script(&game.install, &land)
        .ok_or_else(|| std::io::Error::other("no land script"))
        .and_then(|script| LandProps::read(&game.install, &script, &landscape, false))
    {
        Ok(props) => {
            props.spawn(
                &mut commands,
                &mut meshes,
                &mut materials,
                &mut images,
                &mut inverse_binds,
            );
        }
        Err(error) => eprintln!("{land}: props unavailable: {error}"),
    }
    eprintln!("Showing {land}");
    game.shown_land = land;
}

/// Matches props placed by the land script to the script objects made from
/// the same lines, so scripts can move and remove them.
fn link_props(
    mut commands: Commands,
    game: Res<Game>,
    mut visuals: ResMut<Visuals>,
    props: Query<(Entity, &PropOrigin, &Transform), Without<ScriptLink>>,
) {
    if visuals.linked || props.is_empty() {
        return;
    }
    let world = game.campaign.world();
    let mut taken = std::collections::HashSet::new();
    for (entity, origin, transform) in &props {
        let at = Vec2::new(origin.0.x, -origin.0.z);
        let found = world
            .objects
            .values()
            .filter(|object| !taken.contains(&object.id) && visible_kind(object.kind))
            .map(|object| {
                let placed = object.origin.unwrap_or_else(|| object.flat());
                (placed.distance(at), object.id)
            })
            .filter(|(distance, _)| *distance < 0.75)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, id)) = found {
            taken.insert(id);
            let (base_angle, base_scale) = world
                .get(id)
                .map_or((0.0, 1.0), |object| (object.angle, object.scale));
            commands.entity(entity).insert(ScriptLink {
                id,
                base: *transform,
                base_angle,
                base_scale,
            });
            visuals.by_object.insert(id, entity);
        } else if world
            .removed
            .iter()
            .any(|removed| removed.distance(at) < 0.75)
        {
            // A loaded game where scripts had deleted this object.
            commands.entity(entity).despawn();
        }
    }
    visuals.linked = true;
}

/// Script objects that have a body in the world.
fn visible_kind(kind: ObjectType) -> bool {
    !matches!(
        kind,
        ObjectType::None
            | ObjectType::Marker
            | ObjectType::Town
            | ObjectType::Flock
            | ObjectType::Timer
            | ObjectType::InfluenceRing
            | ObjectType::WeatherThing
            | ObjectType::ComputerPlayer
            | ObjectType::Dance
            | ObjectType::Field
    )
}

/// Lights the land by the hour of the world's day, which scripts set.
fn follow_hour(game: Res<Game>, mut clock: ResMut<SceneClock>) {
    clock.follow(game.campaign.world().game_hour);
}

/// How long a field takes to ripen, in game seconds.
const RIPENING: f64 = 600.0;

/// Ripens the fields from when their land was loaded.
fn grow_fields(
    game: Res<Game>,
    mut sown: Local<(String, f64)>,
    mut fields: Query<(&Crop, &mut Transform)>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let world = game.campaign.world();
    if sown.0 != world.land_name {
        *sown = (world.land_name.clone(), world.time);
    }
    let ripeness = ((world.time - sown.1) / RIPENING) as f32;
    for (crop, mut transform) in &mut fields {
        crop.grow(ripeness, &mut transform, &mut materials);
    }
}

fn script_controls_camera(world: &ScriptWorld) -> bool {
    world.camera.owner.is_some() || !world.camera.arrived()
}

/// Rotate, tilt, zoom and drag the land, as the player would.
fn player_camera(
    mut game: ResMut<Game>,
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    time: Res<Time>,
) {
    let world = &mut game.campaign.host.world;
    if script_controls_camera(world) || world.inside_temple.is_some() {
        return;
    }
    let dt = time.delta_secs();
    // Keys held with Cmd or Ctrl are shortcuts, such as Cmd+S to save.
    let shortcut = command_held(&keys);
    let axis = |positive, negative| {
        if shortcut {
            return 0.0;
        }
        i8::from(keys.pressed(positive)) as f32 - i8::from(keys.pressed(negative)) as f32
    };
    let mut rotate = axis(KeyCode::KeyQ, KeyCode::KeyE) * 70.0 * dt;
    let mut pitch = axis(KeyCode::KeyR, KeyCode::KeyF) * 40.0 * dt;
    if buttons.pressed(MouseButton::Middle) || buttons.pressed(MouseButton::Right) {
        rotate -= motion.delta.x * 0.25;
        pitch += motion.delta.y * 0.15;
    }
    if rotate != 0.0 {
        world.rotate_camera(rotate);
    }
    if pitch != 0.0 {
        world.pitch_camera(pitch);
    }
    let distance = world.camera.position.distance(world.camera.focus);
    let mut zoom = scroll.delta.y * distance * 0.1;
    zoom += axis(KeyCode::Equal, KeyCode::Minus) * distance * dt;
    if zoom != 0.0 {
        world.zoom_camera(zoom);
    }
    let offset = world.camera.focus - world.camera.position;
    let forward = Vec2::new(offset.x, offset.z).normalize_or_zero();
    let right = Vec2::new(-forward.y, forward.x);
    let pan =
        forward * axis(KeyCode::KeyW, KeyCode::KeyS) + right * axis(KeyCode::KeyD, KeyCode::KeyA);
    if pan != Vec2::ZERO {
        let speed = distance.max(40.0) * 0.9;
        let step = pan.normalize() * speed * dt;
        let step = Vec3::new(step.x, 0.0, step.y);
        let camera = &mut world.camera;
        camera.focus += step;
        camera.position += step;
        let ground = world.ground(world.camera.focus);
        let lift = ground.y - world.camera.focus.y;
        world.camera.focus.y += lift;
        world.camera.position.y += lift;
    }
}

/// The hand over `at`, in game coordinates, reaching in from the camera at
/// `eye` with its palm to the land. It keeps about the same size on screen.
fn hand_pose(at: Vec3, eye: Vec3) -> Transform {
    // The loaded mesh has its fingers along +Y, the back of the hand along
    // +Z and the thumb along +X, and reaches 640 units from fingertip to arm.
    const SCREEN_SHARE: f32 = 0.0004;
    let at = world_position(at.to_array());
    let ahead = (at - eye).with_y(0.0).normalize_or(Vec3::Z);
    // Fingers raised, so that the viewer sees the back of the hand rather
    // than looking along it.
    let fingers = (ahead + Vec3::Y * 0.15).normalize();
    let across = ahead.cross(Vec3::Y).normalize_or(Vec3::X);
    let rotation = Quat::from_mat3(&Mat3::from_cols(across, fingers, across.cross(fingers)));
    let scale = eye.distance(at) * SCREEN_SHARE;
    // Hover the palm a little above the land. Mirrored, for a right hand.
    Transform::from_translation(at + Vec3::Y * (2.0 + scale * 240.0))
        .with_rotation(rotation)
        .with_scale(Vec3::new(-scale, scale, scale))
}

/// Where the temple's hall is drawn: high above any land, out of sight.
const TEMPLE_HALL: Vec3 = Vec3::new(0.0, 6000.0, 0.0);

/// Where the camera rests in the temple's main room and which way it looks,
/// found by matching the original's view of the buttons about the pool.
const TEMPLE_REST: Vec3 = Vec3::new(0.0, 13.1, -15.5);
const TEMPLE_GAZE: Vec3 = Vec3::new(0.0, -0.545, 0.839);
const TEMPLE_LENS: f32 = 74.4 * std::f32::consts::PI / 180.0;
/// How long the camera takes to settle there, in seconds.
const TEMPLE_SETTLE: f32 = 1.5;

/// The temple's hall and the camera's way into it.
#[derive(Resource)]
struct TempleHall {
    hall: Entity,
    poses: Vec<(Vec3, Vec3)>,
    seconds_per_pose: f32,
}

/// Shows the inside of the temple while the player is in it, flying the
/// camera in along the original path.
#[allow(clippy::too_many_arguments)]
fn temple_view(
    mut commands: Commands,
    game: Res<Game>,
    library: Option<Res<ModelLibrary>>,
    hall: Option<Res<TempleHall>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut inverse_binds: ResMut<Assets<SkinnedMeshInverseBindposes>>,
    mut view: Query<&mut Transform, With<Camera3d>>,
    mut glows: Query<&mut Transform, (With<Glow>, Without<Camera3d>)>,
    mut lens: Query<&mut Projection, With<Camera3d>>,
    mut visibility: Query<&mut Visibility>,
) {
    let world = game.campaign.world();
    let Some(hall) = hall else {
        if world.inside_temple.is_some()
            && let Some(library) = library
        {
            let mut assets = ModelAssets {
                meshes: &mut meshes,
                materials: &mut materials,
                images: &mut images,
                inverse_binds: &mut inverse_binds,
            };
            match library
                .spawn_temple(
                    Transform::from_translation(TEMPLE_HALL),
                    &mut commands,
                    &mut assets,
                )
                .and_then(|hall| Ok((hall, library.temple_entrance()?)))
            {
                Ok((hall, (poses, seconds_per_pose))) => commands.insert_resource(TempleHall {
                    hall,
                    poses,
                    seconds_per_pose,
                }),
                Err(error) => eprintln!("Temple hall unavailable: {error}"),
            }
        }
        return;
    };
    if let Ok(mut shown) = visibility.get_mut(hall.hall) {
        *shown = if world.inside_temple.is_some() {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }
    let Some(since) = world.inside_temple else {
        if let Ok(mut projection) = lens.single_mut()
            && let Projection::Perspective(perspective) = &mut *projection
            && perspective.fov != LENS
        {
            perspective.fov = LENS;
        }
        return;
    };
    let step = ((world.time - since) as f32 / hall.seconds_per_pose).max(0.0);
    let index = (step as usize).min(hall.poses.len() - 1);
    let next = (index + 1).min(hall.poses.len() - 1);
    let blend = step.fract();
    let (mut position, mut focus) = (
        hall.poses[index].0.lerp(hall.poses[next].0, blend),
        hall.poses[index].1.lerp(hall.poses[next].1, blend),
    );
    // At the path's end the camera rises to look down on the pool.
    let end = hall.poses.len() as f32 * hall.seconds_per_pose;
    let settle = (((world.time - since) as f32 - end) / TEMPLE_SETTLE).clamp(0.0, 1.0);
    let settle = settle * settle * (3.0 - 2.0 * settle);
    position = position.lerp(TEMPLE_REST, settle);
    focus = focus.lerp(TEMPLE_REST + TEMPLE_GAZE * 20.0, settle);
    if let Ok(mut projection) = lens.single_mut()
        && let Projection::Perspective(perspective) = &mut *projection
    {
        perspective.fov = LENS + (TEMPLE_LENS - LENS) * settle;
    }
    if let Ok(mut transform) = view.single_mut() {
        *transform = Transform::from_translation(TEMPLE_HALL + position)
            .looking_at(TEMPLE_HALL + focus, Vec3::Y);
        // The hall stands unturned, so its flames face as the camera does.
        for mut glow in &mut glows {
            glow.rotation = transform.rotation;
        }
    }
}

/// Where the ray under the cursor meets the land, in game coordinates.
fn pick_ground(world: &ScriptWorld, ray: Ray3d) -> Option<Vec3> {
    let mut previous = ray.origin;
    let step = 2.0;
    for i in 1..2500 {
        let point = ray.origin + *ray.direction * (i as f32 * step);
        let game = Vec3::new(point.x, point.y, -point.z);
        if game.y <= world.height(game.x, game.z) {
            // Refine between the last two samples.
            let mut low = previous;
            let mut high = point;
            for _ in 0..12 {
                let middle = (low + high) * 0.5;
                if middle.y <= world.height(middle.x, -middle.z) {
                    high = middle;
                } else {
                    low = middle;
                }
            }
            return Some(Vec3::new(high.x, high.y, -high.z));
        }
        previous = point;
    }
    None
}

/// The script object drawn nearest the cursor, if any is close.
fn pick_object(
    world: &ScriptWorld,
    camera: (&Camera, &GlobalTransform),
    cursor: Vec2,
) -> Option<u32> {
    let (camera, transform) = camera;
    world
        .objects
        .values()
        .filter(|object| object.alive && visible_kind(object.kind))
        .filter(|object| Some(object.id) != world.hand.held)
        .filter_map(|object| {
            let at = world_position(object.position.to_array()) + Vec3::Y * 1.5;
            let screen = camera.world_to_viewport(transform, at).ok()?;
            let depth = transform.translation().distance(at);
            let reach = (40.0 * 300.0 / depth.max(30.0)).clamp(14.0, 48.0);
            let bonus = if object.kind == ObjectType::Highlight {
                0.6
            } else {
                1.0
            };
            let distance = screen.distance(cursor) * bonus;
            (distance < reach && depth < 1500.0).then_some((distance, object.id))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id)
}

/// Clicking, picking up, dropping and throwing with the hand.
/// How near something the hand must be to close on it.
const REACH: f32 = 6.0;

/// The shape the hand takes.
fn grasp(world: &crate::campaign::world::World, pressed: bool) -> Grasp {
    if world.hand.held.is_some() {
        Grasp::Holding
    } else if world.hand.locked.is_some() {
        Grasp::Stroking
    } else if pressed {
        Grasp::Gripping
    } else if world.objects.values().any(|o| {
        o.alive
            && matches!(o.kind, ObjectType::Highlight | ObjectType::Villager)
            && o.position.distance(world.hand.position) < REACH
    }) {
        Grasp::Ready
    } else {
        Grasp::Open
    }
}

fn player_hand(
    mut game: ResMut<Game>,
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    // A capture has none.
    window: Option<Single<&Window, With<PrimaryWindow>>>,
    camera: Single<(&Camera, &GlobalTransform)>,
    mut last_click: Local<Option<(f64, Vec2)>>,
    mut last_hand: Local<Option<bevy::math::Vec3>>,
    mut hand: Single<
        (
            Entity,
            &mut Transform,
            &mut Visibility,
            Option<&mut LayeredRig>,
        ),
        With<HandMarker>,
    >,
    mut commands: Commands,
    children: Query<&Children>,
) {
    // The hand throws a shadow but takes none, its own least of all.
    for part in children.iter_descendants(hand.0) {
        commands.entity(part).insert_if_new(NotShadowReceiver);
    }
    if keys.just_pressed(KeyCode::KeyP) {
        game.paused = !game.paused;
    }
    let shortcut = command_held(&keys);
    let world = &mut game.campaign.host.world;
    world.input.keys = keys
        .get_pressed()
        .filter(|_| !shortcut)
        .filter_map(|key| scan_code(*key))
        .collect();
    if keys.just_pressed(KeyCode::Space) || keys.just_pressed(KeyCode::Enter) {
        if let Some(line) = &mut world.dialogue.line {
            line.read = true;
        }
        world.input.skip_line = true;
    }
    if world.inside_temple.is_some() {
        if keys.just_pressed(KeyCode::Escape) {
            world.inside_temple = None;
        }
        *hand.2 = Visibility::Hidden;
        return;
    }
    let (camera_view, camera_transform) = *camera;
    // A demonstration moves the hand as its recording did.
    let shown = world.hand_demo.as_ref().map(HandDemo::frame);
    let cursor = match shown {
        Some(frame) => camera_view
            .logical_viewport_size()
            .map(|size| frame.mouse * size),
        None => window.and_then(|window| window.cursor_position()),
    };
    let Some(cursor) = cursor else {
        return;
    };
    let ground = camera_view
        .viewport_to_world(camera_transform, cursor)
        .ok()
        .and_then(|ray| pick_ground(world, ray));
    if let Some(point) = ground {
        world.hand.position = point;
        *hand.1 = hand_pose(point, camera_transform.translation());
        *hand.2 = Visibility::Visible;
    } else {
        *hand.2 = Visibility::Hidden;
    }
    let pressed = shown.map_or(buttons.pressed(MouseButton::Left), |frame| frame.held);
    if let Some(rig) = &mut hand.3 {
        rig.doing = Doing::Hand(grasp(world, pressed));
    }
    // The player only watches one.
    if shown.is_some() {
        return;
    }
    if keys.just_pressed(KeyCode::KeyL) {
        world.toggle_leash();
    }
    if let Some(id) = world.hand.locked {
        if keys.just_pressed(KeyCode::KeyX) {
            world.interact(-1.0);
        } else if world.is_pullable(id) {
            // Drag the hand towards the camera to pull the thing up.
            if buttons.pressed(MouseButton::Left)
                && let (Some(point), Some(last)) = (ground, *last_hand)
            {
                let toward_camera = (world.camera.position - world.position(id))
                    .with_y(0.0)
                    .normalize_or_zero();
                world.pull(((point - last).dot(toward_camera) * 2.0).max(0.0));
            }
        } else if buttons.pressed(MouseButton::Left)
            && let Some(point) = ground
            && point.distance(world.position(id)) < 12.0
            && last_hand.is_some_and(|last| last.distance(point) > 0.2)
        {
            world.interact(0.5);
        }
        if keys.just_pressed(KeyCode::Escape) {
            world.hand.locked = None;
        }
    }
    *last_hand = ground;
    if !buttons.just_pressed(MouseButton::Left) && !keys.just_pressed(KeyCode::KeyT) {
        return;
    }
    if keys.just_pressed(KeyCode::KeyT) {
        // Throw what the hand holds towards the land under the cursor.
        if let (Some(id), Some(target)) = (world.hand.held, ground) {
            let from = world.position(id);
            let flat = Vec2::new(target.x - from.x, target.z - from.z);
            let speed = (flat.length() * 1.2).clamp(20.0, 160.0);
            let direction = flat.normalize_or_zero();
            let velocity = Vec3::new(direction.x * speed, speed * 0.5, direction.y * speed);
            world.throw_held(velocity);
        }
        return;
    }
    let now = world.time;
    let double =
        last_click.is_some_and(|(at, place)| now - at < 0.35 && place.distance(cursor) < 8.0);
    *last_click = Some((now, cursor));
    if world.hand.held.is_some() {
        world.drop_held();
        return;
    }
    let target = pick_object(world, (camera_view, camera_transform), cursor);
    // In a fight, clicking the opponent strikes it, clicking the creature
    // blocks and clicking the ground dodges there.
    if let Some(creature) = world.creature
        && let Some(opponent) = world.opponent(creature)
    {
        match target {
            Some(id) if id == opponent => world.punch(),
            Some(id) if id == creature => world.block(),
            _ => {
                if let Some(point) = ground {
                    world.dodge(point);
                }
            }
        }
        return;
    }
    match target {
        Some(id) => {
            let fetched = world.click(id);
            let kind = world.get(id).map(|object| object.kind);
            if fetched || world.hand.locked.is_some() {
                // The leashed creature fetches it, or the hand is locked
                // onto the creature: drag to stroke, X to slap.
            } else if kind == Some(ObjectType::Citadel) {
                world.inside_temple = Some(now);
            } else if kind != Some(ObjectType::Highlight)
                && !keys.pressed(KeyCode::ShiftLeft)
                && !script_controls_camera(world)
            {
                world.pick_up(id);
            }
            if double
                && !world.tie_leash(id)
                && let Some(object) = world.get(id)
            {
                let at = object.position;
                world.double_click(at, true);
            }
        }
        None => {
            if double
                && let Some(point) = ground
                && !script_controls_camera(world)
            {
                world.double_click(point, false);
            }
        }
    }
}

fn capture_frame(mut commands: Commands, capture: Option<ResMut<Capture>>) {
    let Some(mut capture) = capture else {
        return;
    };
    capture.frames += 1;
    if capture.frames != 120 {
        return;
    }
    let output = capture.output.clone();
    commands
        .spawn(bevy::render::view::screenshot::Screenshot::image(
            capture.target.clone(),
        ))
        .observe(
            move |captured: On<bevy::render::view::screenshot::ScreenshotCaptured>,
                  mut exit: MessageWriter<AppExit>| {
                match crate::land_view::write_png(&captured.image, &output) {
                    Ok(()) => {
                        eprintln!("Wrote {}", output.display());
                        exit.write(AppExit::Success);
                    }
                    Err(error) => {
                        eprintln!("{}: {error}", output.display());
                        exit.write(AppExit::error());
                    }
                }
            },
        );
}

/// Whether the platform's shortcut key is down: Cmd on macOS, Ctrl elsewhere.
fn command_held(keys: &ButtonInput<KeyCode>) -> bool {
    if cfg!(target_os = "macos") {
        keys.any_pressed([KeyCode::SuperLeft, KeyCode::SuperRight])
    } else {
        keys.any_pressed([KeyCode::ControlLeft, KeyCode::ControlRight])
    }
}

/// Cmd+S saves the game and Cmd+O carries on from the last save (Ctrl on
/// other platforms).
fn save_and_load(mut game: ResMut<Game>, mut keys: ResMut<ButtonInput<KeyCode>>, time: Res<Time>) {
    let command = command_held(&keys);
    let saving = command && keys.just_pressed(KeyCode::KeyS);
    let loading = command && keys.just_pressed(KeyCode::KeyO);
    if !saving && !loading {
        return;
    }
    // macOS sends no key-up for a key let go while Cmd is down, so S would
    // otherwise stay held and keep the camera panning.
    keys.release(KeyCode::KeyS);
    keys.release(KeyCode::KeyO);
    let Some(path) = game.quicksave.clone() else {
        game.notice = Some((
            "Nowhere to save: HOME is not set".into(),
            time.elapsed_secs_f64() + 4.0,
        ));
        return;
    };
    let message = if saving {
        match game.campaign.save(&path) {
            Ok(()) => format!("Saved to {}", path.display()),
            Err(error) => format!("Could not save to {}: {error}", path.display()),
        }
    } else {
        match Campaign::load(&game.install, &path) {
            Ok(campaign) => {
                game.campaign = campaign;
                // Rebuild the land and its props from the loaded world.
                game.shown_land.clear();
                format!("Loaded {}", path.display())
            }
            Err(error) => format!("Could not load {}: {error}", path.display()),
        }
    };
    eprintln!("{message}");
    game.notice = Some((message, time.elapsed_secs_f64() + 4.0));
}

fn advance_scripts(mut game: ResMut<Game>, movie: Res<movie_view::MovieView>, time: Res<Time>) {
    if game.paused || movie.playing() {
        return;
    }
    let seconds = (time.delta_secs_f64()).min(0.25);
    if let Err(error) = game.campaign.update(seconds) {
        eprintln!("Campaign: {error}");
    }
}

/// World units for one unit of a creature mesh: a young creature, at scale
/// 1, stands about four units tall, measured in the original's choosing scene.
const CREATURE_SIZE: f32 = 0.049;
/// The camera's field of view over the land, from top to bottom.
const LENS: f32 = 55.0 * std::f32::consts::PI / 180.0;

/// The original model a script object is drawn with, if it has a body.
fn look(object: &super::world::Object) -> Option<Look> {
    let subtype = usize::try_from(object.subtype).ok();
    Some(match object.kind {
        ObjectType::Creature | ObjectType::DumbCreature | ObjectType::FemaleCreature => {
            Look::Creature(subtype?)
        }
        ObjectType::Villager => Look::Villager(subtype?, false),
        ObjectType::VillagerChild => Look::Villager(subtype?, true),
        ObjectType::Animal => Look::Animal(subtype?),
        ObjectType::Rock | ObjectType::MobileStatic => Look::MobileStatic(subtype?),
        ObjectType::Feature => Look::Feature(subtype?),
        ObjectType::Abode | ObjectType::Totem | ObjectType::SpellDispenser => Look::Abode(subtype?),
        ObjectType::Tree => Look::Tree(subtype?),
        ObjectType::Reward => Look::Reward,
        ObjectType::Poo => Look::Named("MSH_O_CREATURE_TURD"),
        ObjectType::Highlight => Look::Scroll(
            object
                .highlight
                .map_or(object.subtype, |highlight| highlight.kind),
        ),
        _ => return None,
    })
}

/// Moves rendered entities to where the scripts put their objects and draws
/// objects that scripts created.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn sync_objects(
    mut commands: Commands,
    game: Res<Game>,
    library: Option<ResMut<ModelLibrary>>,
    mut visuals: ResMut<Visuals>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut inverse_binds: ResMut<Assets<SkinnedMeshInverseBindposes>>,
    mut linked: Query<(
        Entity,
        &ScriptLink,
        &mut Transform,
        &mut Visibility,
        Option<&VillagerMotion>,
    )>,
) {
    if !visuals.linked {
        return;
    }
    let world = game.campaign.world();
    for (entity, link, mut transform, mut visibility, motion) in &mut linked {
        let Some(object) = world.get(link.id).filter(|object| object.alive) else {
            *visibility = Visibility::Hidden;
            continue;
        };
        *visibility = Visibility::Inherited;
        let mut target = world_position(object.position.to_array());
        // Scripts place the living by their height above the land at times.
        if matches!(
            object.kind,
            ObjectType::Villager | ObjectType::Creature | ObjectType::Animal
        ) {
            let ground = world.height(object.position.x, object.position.z);
            if target.y < ground {
                target.y = ground + target.y.max(0.0);
            }
        }
        let moving = transform.translation.distance(target) > 0.01;
        transform.translation = target;
        transform.rotation =
            link.base.rotation * Quat::from_rotation_y(-(object.angle - link.base_angle));
        transform.scale = link.base.scale * (object.scale / link.base_scale.max(0.001));
        if let Some(motion) = motion {
            let wanted = if moving || object.motion.is_some() {
                VillagerMotion::Walk
            } else {
                VillagerMotion::Idle
            };
            if *motion != wanted {
                commands.entity(entity).insert(wanted);
            }
        }
    }
    // Objects without a rendered body yet.
    let Some(mut library) = library else {
        return;
    };
    let mut assets = ModelAssets {
        meshes: &mut meshes,
        materials: &mut materials,
        images: &mut images,
        inverse_binds: &mut inverse_binds,
    };
    for object in world.objects.values() {
        if !object.alive || visuals.by_object.contains_key(&object.id) {
            continue;
        }
        let Some(look) = look(object) else {
            continue;
        };
        let size = match look {
            Look::Creature(_) => CREATURE_SIZE,
            _ => 1.0,
        };
        // A creature's mesh looks the other way from the rest.
        let front = match look {
            Look::Creature(_) => std::f32::consts::PI,
            _ => 0.0,
        };
        let base = Transform::from_translation(world_position(object.position.to_array()))
            .with_rotation(Quat::from_rotation_y(front - object.angle))
            .with_scale(Vec3::splat(object.scale * size));
        let Some(entity) = library.spawn(look, base, &mut commands, &mut assets) else {
            // Remember that it has no body, so it is not tried again.
            visuals.by_object.insert(object.id, Entity::PLACEHOLDER);
            continue;
        };
        commands.entity(entity).insert((
            LandEntity,
            ScriptLink {
                id: object.id,
                base,
                base_angle: object.angle,
                base_scale: object.scale,
            },
        ));
        if matches!(look, Look::Villager(..)) {
            commands.entity(entity).insert(VillagerMotion::Idle);
        }
        visuals.by_object.insert(object.id, entity);
    }
}

/// Tells each creature's body what the creature is doing.
fn drive_creatures(
    game: Res<Game>,
    mut creatures: Query<(&ScriptLink, &mut CreatureActivity)>,
    mut health: Local<std::collections::HashMap<u32, (f32, f64)>>,
) {
    let world = game.campaign.world();
    for (link, mut activity) in &mut creatures {
        let Some(object) = world.get(link.id) else {
            continue;
        };
        // A blow that lands shows for a moment.
        let strength = object.properties.get(&FIGHT_HEALTH).copied().unwrap_or(1.0);
        let (last, hit_until) = health.entry(link.id).or_insert((strength, 0.0));
        if strength < *last - 0.02 {
            *hit_until = world.time + 0.8;
        }
        *last = strength;
        let stroke = object
            .properties
            .get(&INTERACTION)
            .copied()
            .filter(|_| world.hand.locked == Some(link.id))
            .unwrap_or(0.0);
        let wanted = if let Some(motion) = &object.motion {
            CreatureActivity::Move(motion.speed)
        } else if world.is_fighting(link.id) {
            match world.fight_action(link.id) {
                fight::STRIKE => CreatureActivity::Strike,
                fight::BLOCK => CreatureActivity::Block,
                fight::DODGE => CreatureActivity::Dodge,
                _ if world.time < *hit_until => CreatureActivity::Hit,
                _ => CreatureActivity::Stance,
            }
        } else if stroke > 0.0 {
            CreatureActivity::Stroked
        } else if stroke < 0.0 {
            CreatureActivity::Slapped
        } else {
            match object.properties.get(&ACTION).copied().unwrap_or(0.0) as i32 {
                // `SitDown`, the two sleeps, `BeFrightenedOnTheSpot` and the
                // casting actions the scripts use, from the action table in
                // `info.dat`.
                81 => CreatureActivity::Sit,
                17 | 78 => CreatureActivity::Sleep,
                174 => CreatureActivity::Frightened,
                96 | 99 | 120 => CreatureActivity::Cast,
                _ => CreatureActivity::Stand,
            }
        };
        if *activity != wanted {
            *activity = wanted;
        }
    }
}

/// How far the camera stays above the land beneath it.
const CAMERA_CLEARANCE: f32 = 1.0;

fn sync_camera(
    game: Res<Game>,
    mut mood: ResMut<SkyMood>,
    mut view: Single<&mut Transform, With<Camera3d>>,
) {
    mood.0 = game.campaign.world().alignment;
    if game.campaign.world().inside_temple.is_some() {
        return;
    }
    let world = game.campaign.world();
    let camera = &world.camera;
    // A camera under the land was placed by its height above it: raise it,
    // and what it looks at by as much.
    let ground = world.height(camera.position.x, camera.position.z);
    let lift = Vec3::Y
        * if camera.position.y < ground {
            ground
        } else {
            0.0
        };
    let mut position = world_position(camera.position.to_array()) + lift;
    // One that barely clears a ridge would cut into it.
    position.y = position.y.max(ground + CAMERA_CLEARANCE);
    let focus = world_position(camera.focus.to_array()) + lift;
    if position.distance(focus) > 0.01 {
        **view = Transform::from_translation(position).looking_at(focus, Vec3::Y);
    }
}

/// Drops the original text's formatting codes, such as `$m1` for a mouse
/// button picture.
fn display_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '$' && chars.peek().is_some_and(|c| c.is_ascii_alphabetic()) {
            chars.next();
            while chars.peek().is_some_and(|c| c.is_ascii_digit()) {
                chars.next();
            }
            continue;
        }
        out.push(ch);
    }
    out.trim().to_owned()
}

/// Lays out the texts scripts draw on the screen, such as the credits,
/// in the frames the scripts give them.
fn draw_captions(
    mut commands: Commands,
    game: Res<Game>,
    camera: Single<&Camera, With<Camera3d>>,
    root: Single<Entity, With<Caption>>,
    mut shown: Local<Vec<(String, [u32; 5])>>,
) {
    let texts: Vec<_> = game
        .campaign
        .world()
        .screen_texts
        .iter()
        .map(|text| (text.text.clone(), text.frame.map(f32::to_bits)))
        .collect();
    if *shown == texts {
        return;
    }
    let Some(Vec2 {
        x: window_width,
        y: height,
    }) = camera.logical_viewport_size()
    else {
        return;
    };
    commands.entity(*root).despawn_children();
    commands.entity(*root).with_children(|root| {
        for (text, frame) in &texts {
            let [left, top, width, _, size] = frame.map(f32::from_bits);
            root.spawn(Node {
                position_type: PositionType::Absolute,
                left: percent(left * 100.0),
                top: percent(top * 100.0),
                width: percent(width * 100.0),
                justify_content: JustifyContent::Center,
                ..default()
            })
            .with_child((
                Node::default(),
                GameText {
                    text: display_text(text),
                    height: (size * height).clamp(10.0, 72.0),
                    wrap: width * window_width,
                    colour: Color::srgb(1.0, 0.95, 0.8),
                    voice: Voice::Plain,
                },
            ));
        }
    });
    *shown = texts;
}

/// The shortcut key's name in on-screen help.
const SHORTCUT: &str = if cfg!(target_os = "macos") {
    "Cmd"
} else {
    "Ctrl"
};

/// How many subtitles show at once.
const SUBTITLES: usize = 4;
/// Each subtitle's size and brightness against the newest.
const SUBTITLE_LOOKS: [(f32, f32); SUBTITLES] = [(1.0, 1.0), (0.82, 0.8), (0.72, 0.7), (0.66, 0.6)];
/// The newest subtitle's line height, in window heights.
const SUBTITLE_HEIGHT: f32 = 0.033;

/// The plain wheeled mouse from the original's sheet of mouse pictures.
fn mouse_picture(install: &Path) -> io::Result<Image> {
    // The sheet is four cells by four; this one starts the third row.
    const CELL: usize = 64;
    const ROW: usize = 2;
    let (side, sheet) = read_texture(install, "Data/Textures/mousehelp.raw")?;
    let side = side as usize;
    if side < CELL * 4 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the sheet of mouse pictures is too small",
        ));
    }
    let pixels = (ROW * CELL..(ROW + 1) * CELL)
        .flat_map(|y| &sheet[y * side * 4..(y * side + CELL) * 4])
        .copied()
        .collect();
    Ok(Image::new(
        Extent3d {
            width: CELL as u32,
            height: CELL as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    ))
}

/// The colour the original writes a narrator's words in: the good advisor's
/// pale gold, the evil one's rose, and white for everyone else.
fn narrator_look(narrator: &str) -> ([f32; 3], Voice) {
    match narrator {
        "GOOD_SPIRIT" => ([0.93, 0.93, 0.72], Voice::GoodSpirit),
        "EVIL_SPIRIT" => ([1.0, 0.7, 0.68], Voice::EvilSpirit),
        _ => ([1.0; 3], Voice::Other),
    }
}

/// Shows what is being said, with what was said before below it.
fn draw_subtitles(
    game: Res<Game>,
    camera: Single<&Camera, With<Camera3d>>,
    mut band: Single<&mut Visibility, (With<DialogueBox>, Without<ContinueMouse>)>,
    mut mouse: Query<&mut Visibility, With<ContinueMouse>>,
    lines: Query<(Entity, &DialogueLine)>,
    prompt: Single<Entity, With<ContinuePrompt>>,
    mut commands: Commands,
    mut shown: Local<Vec<GameText>>,
) {
    let host = &game.campaign.host;
    let world = &host.world;
    let mut said = Vec::new();
    if let Some(current) = &world.dialogue.line
        && (!current.read || !host.line_finished())
    {
        let text_of = |id| {
            host.text.get(id).map_or_else(
                || (format!("<text {id}>"), ([1.0; 3], Voice::Other)),
                |entry| (entry.text.clone(), narrator_look(&entry.narrator)),
            )
        };
        said.push(current.temporary.clone().map_or_else(
            || text_of(current.text),
            |text| (text, ([1.0; 3], Voice::Other)),
        ));
        let mut earlier = world.dialogue.history.iter().rev().peekable();
        if current.temporary.is_none() {
            earlier.next_if_eq(&&current.text);
        }
        said.extend(earlier.take(SUBTITLES - 1).map(|&id| text_of(id)));
    }
    **band = if said.is_empty() {
        Visibility::Hidden
    } else {
        Visibility::Visible
    };
    let Some(screen) = camera.logical_viewport_size() else {
        return;
    };
    let newest = screen.y * SUBTITLE_HEIGHT;
    let wrap = screen.x * 0.8;
    let mut texts: Vec<GameText> = (0..SUBTITLES)
        .map(|age| {
            let (size, light) = SUBTITLE_LOOKS[age];
            let (text, ([r, g, b], voice)) = said
                .get(age)
                .map_or((String::new(), ([1.0; 3], Voice::Other)), |(t, look)| {
                    (display_text(t), *look)
                });
            GameText {
                text,
                height: newest * size,
                wrap,
                colour: Color::srgb(r * light, g * light, b * light),
                voice,
            }
        })
        .collect();
    let waiting = world
        .dialogue
        .line
        .as_ref()
        .is_some_and(|line| line.awaits_click && !line.read);
    for mut visibility in &mut mouse {
        // Inherited, so that it goes with the band.
        *visibility = if waiting {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
    }
    // After the lines, so that a change to it alone redraws.
    texts.push(GameText {
        text: if waiting { "Continue" } else { "" }.to_owned(),
        height: newest * 0.8,
        wrap,
        colour: Color::srgb(1.0, 0.85, 0.25),
        voice: Voice::Plain,
    });
    if *shown == texts {
        return;
    }
    for (entity, line) in &lines {
        commands.entity(entity).insert(texts[line.0].clone());
    }
    commands.entity(*prompt).insert(texts[SUBTITLES].clone());
    *shown = texts;
}

#[allow(clippy::type_complexity)]
fn draw_ui(
    game: Res<Game>,
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    mut help: ResMut<Help>,
    mut status: Single<&mut Text, With<StatusLine>>,
    mut bars: Query<&mut Visibility, (With<Widescreen>, Without<TempleOverlay>)>,
    mut curtain: Single<&mut BackgroundColor, With<FadeCurtain>>,
    mut temple: Single<&mut Visibility, (With<TempleOverlay>, Without<Widescreen>)>,
) {
    let host = &game.campaign.host;
    let world = &host.world;
    if keys.just_pressed(KeyCode::F1) {
        help.0 = !help.0;
    }
    let challenges: Vec<String> = world
        .challenges
        .iter()
        .filter_map(|challenge| {
            host.text
                .get(challenge.title)
                .map(|entry| display_text(&entry.text))
        })
        .collect();
    let notice = game
        .notice
        .as_ref()
        .filter(|(_, until)| time.elapsed_secs_f64() < *until)
        .map_or(String::new(), |(message, _)| format!("   {message}"));
    status.0 = if !help.0 {
        notice.trim_start().to_owned()
    } else {
        format!(
            "{}   {}{}{notice}\nWASD pan | Q/E or right drag rotate | R/F tilt | wheel zoom | click act | Shift+click look | T throw | L leash | Space next line | P pause | {SHORTCUT}+S save | {SHORTCUT}+O load",
            world.land_name,
            if challenges.is_empty() {
                String::new()
            } else {
                format!("Challenges: {}", challenges.join(", "))
            },
            if game.paused { "   [paused]" } else { "" },
        )
    };
    for mut bar in &mut bars {
        *bar = if world.camera.widescreen {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
    }
    let level = world.fade.level(world.time).clamp(0.0, 1.0);
    let [r, g, b] = world.fade.colour;
    curtain.0 = if world.movie.is_some() {
        Color::BLACK
    } else {
        Color::srgba(r, g, b, level)
    };
    **temple = if world.inside_temple.is_some() {
        Visibility::Visible
    } else {
        Visibility::Hidden
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_formatting_codes() {
        assert_eq!(
            display_text("Hold the button to rotate. $m1"),
            "Hold the button to rotate."
        );
        assert_eq!(display_text("keys $m15 $m7 $m8"), "keys");
    }
}

/// The DirectInput scan code scripts use for `key`, for `KEY_DOWN`.
fn scan_code(key: KeyCode) -> Option<i32> {
    use KeyCode::*;
    const LETTERS: [(KeyCode, i32); 26] = [
        (KeyQ, 16),
        (KeyW, 17),
        (KeyE, 18),
        (KeyR, 19),
        (KeyT, 20),
        (KeyY, 21),
        (KeyU, 22),
        (KeyI, 23),
        (KeyO, 24),
        (KeyP, 25),
        (KeyA, 30),
        (KeyS, 31),
        (KeyD, 32),
        (KeyF, 33),
        (KeyG, 34),
        (KeyH, 35),
        (KeyJ, 36),
        (KeyK, 37),
        (KeyL, 38),
        (KeyZ, 44),
        (KeyX, 45),
        (KeyC, 46),
        (KeyV, 47),
        (KeyB, 48),
        (KeyN, 49),
        (KeyM, 50),
    ];
    const DIGITS: [KeyCode; 10] = [
        Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9, Digit0,
    ];
    if let Some((_, code)) = LETTERS.iter().find(|(k, _)| *k == key) {
        return Some(*code);
    }
    if let Some(index) = DIGITS.iter().position(|k| *k == key) {
        return Some(2 + index as i32);
    }
    Some(match key {
        Escape => 1,
        Backspace => 14,
        Tab => 15,
        Enter => 28,
        ControlLeft => 29,
        ShiftLeft => 42,
        ShiftRight => 54,
        AltLeft => 56,
        Space => 57,
        F1 => 59,
        ArrowUp => 200,
        ArrowLeft => 203,
        ArrowRight => 205,
        ArrowDown => 208,
        _ => return None,
    })
}

#[cfg(test)]
mod physics_smoke;

use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, BufReader, BufWriter, Write},
    path::{Path, PathBuf},
    process::{ExitCode, Termination},
    sync::Arc,
    time::{Duration, Instant},
};

use avian3d::prelude::{Friction, RigidBody};
use bevy::{
    app::ScheduleRunnerPlugin,
    asset::RenderAssetUsages,
    camera::RenderTarget,
    core_pipeline::tonemapping::Tonemapping,
    image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor},
    input::mouse::AccumulatedMouseMotion,
    mesh::{Indices, PrimitiveTopology, skinning::SkinnedMeshInverseBindposes},
    prelude::*,
    render::{
        render_resource::{Extent3d, TextureDimension, TextureFormat},
        view::{
            DebandDither,
            screenshot::{Screenshot, ScreenshotCaptured},
        },
    },
    winit::WinitPlugin,
};
use serde::Deserialize;

use crate::{
    land_animals::LandAnimalsPlugin,
    land_environment::{LandEnvironmentPlugin, LandSurface, SceneClock, Sky, WaterSurface},
    land_physics::{LandPhysicsPlugin, TerrainColliderBuilder, TerrainGround, ThrowControlsPlugin},
    land_props::{
        AnimalAnimationPlugin, AnimationMode, FootprintPlugin, Ground, LandProps,
        VillagerAnimationPlugin, VillagerPlayback,
    },
    land_spells::LandSpellsPlugin,
    land_villages::{Navigation, VillageSimulationPlugin},
    legacy::{Block, CELL_SIDE, CELLS, Landscape},
};

const TEXELS: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CampaignLand(&'static str);

impl CampaignLand {
    pub const FIRST: Self = Self("Land1");
    pub const ALL: [Self; 6] = [
        Self::FIRST,
        Self("Land2"),
        Self("Land3"),
        Self("Land4"),
        Self("Land5"),
        Self("LandT"),
    ];

    pub fn parse(name: &std::ffi::OsStr) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|land| name.eq_ignore_ascii_case(land.0))
    }

    fn landscape_path(self, install: &Path) -> PathBuf {
        install
            .join("Data/Landscape")
            .join(format!("{}.lnd", self.0))
    }

    fn script_path(self, install: &Path) -> PathBuf {
        install.join("Scripts").join(format!("{}.txt", self.0))
    }
}

#[derive(Deserialize)]
struct CameraPose {
    position: [f32; 3],
    target: [f32; 3],
    fov_degrees: f32,
}

impl CameraPose {
    fn transform(&self) -> Transform {
        Transform::from_translation(world_position(self.position))
            .looking_at(world_position(self.target), Vec3::Y)
    }

    fn validate(&self) -> io::Result<()> {
        let direction = Vec3::from_array(self.target) - Vec3::from_array(self.position);
        if !(1.0..179.0).contains(&self.fov_degrees)
            || !direction.is_finite()
            || direction.xz().length_squared() < 0.0001
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid observed camera pose",
            ));
        }
        Ok(())
    }
}

pub(crate) fn world_position([x, y, z]: [f32; 3]) -> Vec3 {
    Vec3::new(x, y, -z)
}

#[derive(Deserialize)]
struct DrydockFrame {
    resolution: [u32; 2],
    observed_camera: CameraPose,
    #[serde(default)]
    virtual_seconds: f32,
}

#[derive(Resource)]
struct TerrainSource {
    landscape: Arc<Landscape>,
    props: Option<LandProps>,
    overview: Transform,
}

#[derive(Resource)]
struct Capture {
    frame: DrydockFrame,
    output: PathBuf,
    target: Option<Handle<Image>>,
    deadline: Instant,
}

pub struct CaptureOptions<'a> {
    sidecar: &'a Path,
    output: &'a Path,
    hour: f32,
    wave_seconds: Option<f32>,
    villagers: AnimationMode,
}

impl<'a> CaptureOptions<'a> {
    pub fn parse(
        sidecar: &'a Path,
        output: &'a Path,
        settings: &[OsString],
    ) -> Result<Self, &'static str> {
        let number = |value: &OsString| {
            value
                .to_str()
                .and_then(|value| value.parse::<f32>().ok())
                .filter(|value| value.is_finite())
                .ok_or("expected numeric capture settings")
        };
        let hour = settings.first().map(number).transpose()?.unwrap_or(17.4);
        let wave_seconds = settings.get(1).map(number).transpose()?;
        let villagers = match settings.get(2).and_then(|value| value.to_str()) {
            Some("walk") => AnimationMode::Walk,
            Some("idle") | None => AnimationMode::Idle,
            Some(_) => return Err("villager capture mode must be idle or walk"),
        };
        if !(0.0..24.0).contains(&hour) || wave_seconds.is_some_and(|value| value < 0.0) {
            return Err("hour must be in [0, 24) and wave seconds must be nonnegative");
        }
        Ok(Self {
            sidecar,
            output,
            hour,
            wave_seconds,
            villagers,
        })
    }
}

pub fn run(
    install: &Path,
    land: CampaignLand,
    capture: Option<CaptureOptions<'_>>,
) -> Result<ExitCode, Box<dyn std::error::Error>> {
    let install = install.canonicalize()?;
    let capture = capture
        .map(|options| make_capture(&install, options))
        .transpose()?;
    let landscape_path = land.landscape_path(&install);
    let landscape = Arc::new(Landscape::read(&landscape_path)?);
    let overview = overview(land, &landscape);
    eprintln!(
        "Loaded {}.lnd: {} blocks, {} terrain triangles",
        land.0,
        landscape.blocks.len(),
        landscape.blocks.len() * CELLS * CELLS * 2
    );
    let props = LandProps::read(
        &install,
        &land.script_path(&install),
        &landscape,
        capture.is_none(),
    )?;
    let mut app = App::new();
    match Sky::read(&install) {
        Ok(sky) => {
            app.insert_resource(sky);
        }
        Err(error) => eprintln!("Sky unavailable: {error}"),
    }
    if let Some((capture, clock, villagers)) = capture {
        app.add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: None,
                    exit_condition: bevy::window::ExitCondition::DontExit,
                    ..default()
                })
                .disable::<WinitPlugin>(),
        )
        .add_plugins(ScheduleRunnerPlugin::run_loop(Duration::from_millis(16)))
        .insert_resource(capture)
        .insert_resource(clock)
        .insert_resource(villagers)
        .add_systems(Update, capture_frame);
    } else {
        app.add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: format!("{}.lnd — Terrain Viewer", land.0),
                resolution: (1280, 800).into(),
                ..default()
            }),
            ..default()
        }))
        .insert_resource(SceneClock::interactive())
        .insert_resource(VillagerPlayback::interactive())
        .add_plugins((
            LandPhysicsPlugin,
            ThrowControlsPlugin,
            LandSpellsPlugin,
            VillageSimulationPlugin,
            LandAnimalsPlugin,
        ))
        .add_systems(Update, fly_camera);
    }
    app.insert_resource(TerrainSource {
        landscape,
        props: Some(props),
        overview,
    })
    .add_plugins((
        LandEnvironmentPlugin,
        VillagerAnimationPlugin,
        FootprintPlugin,
        AnimalAnimationPlugin,
    ))
    .add_systems(Startup, setup_land);
    Ok(app.run().report())
}

fn overview(land: CampaignLand, landscape: &Landscape) -> Transform {
    if land == CampaignLand::FIRST {
        return Transform::from_xyz(1580.0, 510.0, -1970.0)
            .looking_at(Vec3::new(2200.0, 28.0, -2520.0), Vec3::Y);
    }
    let mut min = Vec2::splat(f32::INFINITY);
    let mut max = Vec2::splat(f32::NEG_INFINITY);
    for block in &landscape.blocks {
        let origin = Vec2::from_array(block.origin);
        min = min.min(origin);
        max = max.max(origin + Vec2::splat(CELLS as f32 * CELL_SIDE));
    }
    let center = (min + max) * 0.5;
    let extent = (max - min).max_element();
    let target = world_position([center.x, 40.0, center.y]);
    Transform::from_translation(target + Vec3::new(-0.4, 0.72, 0.52) * extent)
        .looking_at(target, Vec3::Y)
}

fn make_capture(
    install: &Path,
    options: CaptureOptions<'_>,
) -> Result<(Capture, SceneClock, VillagerPlayback), Box<dyn std::error::Error>> {
    let CaptureOptions {
        sidecar,
        output,
        hour,
        wave_seconds,
        villagers,
    } = options;
    let frame: DrydockFrame = serde_json::from_reader(BufReader::new(File::open(sidecar)?))?;
    frame.observed_camera.validate()?;
    if frame
        .resolution
        .iter()
        .any(|side| !(1..=4096).contains(side))
    {
        return Err("unsupported capture resolution".into());
    }
    let name = output.file_name().ok_or("missing output file name")?;
    let parent = output
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let output = parent.canonicalize()?.join(name);
    if output.starts_with(install)
        || output
            .extension()
            .is_none_or(|ext| !ext.eq_ignore_ascii_case("png"))
    {
        return Err("choose a PNG output path outside the installation".into());
    }
    if fs::symlink_metadata(&output).is_ok() {
        return Err(format!("output already exists: {}", output.display()).into());
    }
    let wave_seconds = wave_seconds.unwrap_or(frame.virtual_seconds);
    if !wave_seconds.is_finite() || wave_seconds < 0.0 {
        return Err("invalid wave time in the Drydock sidecar".into());
    }
    let clock = SceneClock::capture(hour, wave_seconds);
    Ok((
        Capture {
            frame,
            output,
            target: None,
            deadline: Instant::now() + Duration::from_secs(60),
        },
        clock,
        VillagerPlayback::capture(villagers, wave_seconds),
    ))
}

fn setup_land(
    mut commands: Commands,
    mut source: ResMut<TerrainSource>,
    capture: Option<ResMut<Capture>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut surfaces: ResMut<Assets<LandSurface>>,
    clock: Res<SceneClock>,
    mut images: ResMut<Assets<Image>>,
    mut inverse_binds: ResMut<Assets<SkinnedMeshInverseBindposes>>,
) {
    spawn_terrain(
        &mut commands,
        &source.landscape,
        &mut meshes,
        &mut surfaces,
        &mut images,
        &clock,
        capture.is_none(),
    );
    commands.insert_resource(Ground(source.landscape.clone()));
    if let Some(props) = source.props.take() {
        let obstacles = props.spawn(
            &mut commands,
            &mut meshes,
            &mut materials,
            &mut images,
            &mut inverse_binds,
        );
        if capture.is_none() {
            commands.insert_resource(Navigation::build(source.landscape.clone(), &obstacles));
        }
    }
    commands.remove_resource::<TerrainSource>();

    let (pose, target, fov) = if let Some(mut capture) = capture {
        let [width, height] = capture.frame.resolution;
        let image = images.add(Image::new_target_texture(
            width,
            height,
            TextureFormat::Rgba8UnormSrgb,
            None,
        ));
        capture.target = Some(image.clone());
        capture.deadline = Instant::now() + Duration::from_secs(60);
        let lens = capture.frame.observed_camera.fov_degrees.to_radians();
        let aspect = width as f32 / height as f32;
        let vertical_fov = 2.0 * ((lens * 0.5).tan() / aspect).atan();
        (
            capture.frame.observed_camera.transform(),
            RenderTarget::Image(image.into()),
            vertical_fov,
        )
    } else {
        (
            source.overview,
            RenderTarget::default(),
            55.0_f32.to_radians(),
        )
    };
    commands.spawn((
        Camera3d::default(),
        target,
        Projection::Perspective(PerspectiveProjection {
            fov,
            near: 0.25,
            far: 14_000.0,
            ..default()
        }),
        Tonemapping::None,
        DebandDither::Disabled,
        pose,
    ));
}

/// Spawns the land's terrain blocks, the sea around them and, with
/// `collide`, the terrain collider. Returns the spawned entities.
pub(crate) fn spawn_terrain(
    commands: &mut Commands,
    landscape: &Landscape,
    meshes: &mut Assets<Mesh>,
    surfaces: &mut Assets<LandSurface>,
    images: &mut Assets<Image>,
    clock: &SceneClock,
    collide: bool,
) -> Vec<Entity> {
    let mut entities = Vec::new();
    let mut terrain_collider = collide.then(TerrainColliderBuilder::default);
    let detail = landscape
        .detail
        .as_ref()
        .map(|grain| images.add(detail_texture(grain.clone())));
    for block in &landscape.blocks {
        let texture = images.add(block_texture(landscape, block));
        let mesh = block_mesh(landscape, block);
        if let Some(terrain_collider) = &mut terrain_collider {
            terrain_collider.add_block(&mesh);
        }
        entities.push(
            commands
                .spawn((
                    Mesh3d(meshes.add(mesh)),
                    MeshMaterial3d(surfaces.add(LandSurface {
                        base: StandardMaterial {
                            // Matched against captures of the original, which
                            // lights its land more dimly than its models.
                            // Alpha marks water, so it stays one.
                            base_color: Color::linear_rgb(0.5, 0.56, 0.45),
                            base_color_texture: Some(texture),
                            perceptual_roughness: 1.0,
                            reflectance: 0.0,
                            ..default()
                        },
                        extension: WaterSurface::new(false, clock).with_detail(detail.clone()),
                    })),
                ))
                .id(),
        );
    }
    if let Some(collider) = terrain_collider.and_then(TerrainColliderBuilder::build) {
        entities.push(
            commands
                .spawn((
                    RigidBody::Static,
                    collider,
                    TerrainGround,
                    Friction::new(0.82),
                    Transform::IDENTITY,
                ))
                .id(),
        );
    }
    entities.push(
        commands
            .spawn((
                Mesh3d(meshes.add(Plane3d::default().mesh().size(24_000.0, 24_000.0))),
                MeshMaterial3d(surfaces.add(LandSurface {
                    base: StandardMaterial::default(),
                    extension: WaterSurface::new(true, clock),
                })),
                Transform::from_xyz(2560.0, -0.06, -2560.0),
            ))
            .id(),
    );
    entities
}

fn capture_frame(
    mut commands: Commands,
    capture: Res<Capture>,
    mut frames: Local<u32>,
    mut exit: MessageWriter<AppExit>,
) {
    if Instant::now() > capture.deadline {
        eprintln!("timed out waiting for the Bevy terrain frame");
        exit.write(AppExit::error());
        return;
    }
    *frames += 1;
    if *frames == 90
        && let Some(target) = &capture.target
    {
        let output = capture.output.clone();
        commands.spawn(Screenshot::image(target.clone())).observe(
            move |captured: On<ScreenshotCaptured>, mut exit: MessageWriter<AppExit>| {
                match write_png(&captured.image, &output) {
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
}

pub(crate) fn write_png(image: &Image, output: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let pixels = image.clone().try_into_dynamic()?;
    let mut file = BufWriter::new(File::create_new(output)?);
    let result = pixels
        .write_to(&mut file, image::ImageFormat::Png)
        .map_err(io::Error::other)
        .and_then(|_| file.flush());
    if let Err(error) = result {
        drop(file);
        let _ = fs::remove_file(output);
        return Err(error.into());
    }
    Ok(())
}

fn block_mesh(land: &Landscape, block: &Block) -> Mesh {
    let mut positions = Vec::new();
    let mut uvs = Vec::new();
    let mut indices = Vec::new();
    for z in 0..=CELLS {
        for x in 0..=CELLS {
            positions.push(
                world_position([
                    block.origin[0] + x as f32 * CELL_SIDE,
                    land.cell(block, x, z).height(),
                    block.origin[1] + z as f32 * CELL_SIDE,
                ])
                .to_array(),
            );
            uvs.push([x as f32 / CELLS as f32, z as f32 / CELLS as f32]);
            if x < CELLS && z < CELLS {
                let a = (z * (CELLS + 1) + x) as u32;
                let b = a + 1;
                let c = a + (CELLS + 1) as u32;
                let d = c + 1;
                if land.cell(block, x, z).split() {
                    indices.extend([a, b, c, b, d, c]);
                } else {
                    indices.extend([a, b, d, a, d, c]);
                }
            }
        }
    }
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_indices(Indices::U32(indices));
    mesh.compute_smooth_normals();
    mesh
}

/// The grain of nearby ground, repeating across the land.
fn detail_texture(grain: Vec<u8>) -> Image {
    let mut image = Image::new(
        Extent3d {
            width: 256,
            height: 256,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        grain,
        TextureFormat::R8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        ..ImageSamplerDescriptor::linear()
    });
    image
}

fn block_texture(land: &Landscape, block: &Block) -> Image {
    let grid: Vec<_> = (0..=CELLS)
        .flat_map(|z| {
            (0..=CELLS).map(move |x| {
                (
                    land.cell(block, x, z),
                    land.layers(block, x, z),
                    land.water_at(block, x, z),
                )
            })
        })
        .collect();
    let mut pixels = vec![255; TEXELS * TEXELS * 4];
    for (i, pixel) in pixels.chunks_exact_mut(4).enumerate() {
        let (u, v) = (i % TEXELS, i / TEXELS);
        let span = TEXELS / CELLS;
        let corner = (v / span) * (CELLS + 1) + (u / span);
        let tx = ((u % span) as f32 + 0.5) / span as f32;
        let tz = ((v % span) as f32 + 0.5) / span as f32;
        let ids = [corner, corner + 1, corner + CELLS + 1, corner + CELLS + 2];
        let weights = grid[corner].0.triangle_weights(tx, tz);
        let mut color = [0.0; 3];
        let mut water = 0.0;
        for (index, weight) in ids.into_iter().zip(weights) {
            if weight == 0.0 {
                continue;
            }
            let (cell, layers, coverage) = grid[index];
            let brightness = f32::from(cell.light) / 255.0;
            let sample = land.sample(layers, u, v);
            water += coverage * weight;
            for channel in 0..3 {
                color[channel] += sample[channel] * brightness * weight;
            }
        }
        for channel in 0..3 {
            pixel[channel] = (color[channel] * 255.0).round() as u8;
        }
        pixel[3] = (water * 255.0).round() as u8;
    }
    Image::new(
        Extent3d {
            width: TEXELS as u32,
            height: TEXELS as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    )
}

fn fly_camera(
    mut view: Single<&mut Transform, With<Camera3d>>,
    motion: Res<AccumulatedMouseMotion>,
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time>,
) {
    if mouse.pressed(MouseButton::Right) {
        let (yaw, pitch, _) = view.rotation.to_euler(EulerRot::YXZ);
        view.rotation = Quat::from_euler(
            EulerRot::YXZ,
            yaw - motion.delta.x * 0.0025,
            (pitch - motion.delta.y * 0.0025).clamp(-1.54, 1.54),
            0.0,
        );
    }
    let axis = |positive, negative| {
        i8::from(keys.pressed(positive)) as f32 - i8::from(keys.pressed(negative)) as f32
    };
    let direction = *view.forward() * axis(KeyCode::KeyW, KeyCode::KeyS)
        + *view.right() * axis(KeyCode::KeyD, KeyCode::KeyA)
        + Vec3::Y * axis(KeyCode::KeyE, KeyCode::KeyQ);
    let speed = if keys.pressed(KeyCode::ShiftLeft) {
        460.0
    } else {
        100.0
    };
    view.translation += direction.normalize_or_zero() * speed * time.delta_secs();
}

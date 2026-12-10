use std::{fs, io, path::Path};

use bevy::{
    asset::{RenderAssetUsages, embedded_asset},
    camera::visibility::NoFrustumCulling,
    image::ImageSampler,
    light::{CascadeShadowConfigBuilder, NotShadowCaster},
    mesh::{Indices, PrimitiveTopology},
    pbr::{ExtendedMaterial, MaterialExtension, MaterialPlugin},
    prelude::*,
    render::render_resource::{AsBindGroup, Extent3d, TextureDimension, TextureFormat},
    shader::ShaderRef,
};

pub type LandSurface = ExtendedMaterial<StandardMaterial, WaterSurface>;

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct WaterSurface {
    #[uniform(100)]
    water: Vec4,
    #[uniform(100)]
    sun: Vec4,
    /// The rocky grain seen on ground close to the camera.
    #[texture(101)]
    #[sampler(102)]
    detail: Option<Handle<Image>>,
}

impl WaterSurface {
    pub fn new(ocean: bool, clock: &SceneClock) -> Self {
        let lighting = clock.lighting();
        Self {
            water: Vec4::new(
                clock.wave_seconds,
                f32::from(ocean),
                lighting.daylight,
                lighting.twilight,
            ),
            sun: lighting.direction.extend(lighting.elevation),
            detail: None,
        }
    }
}

impl WaterSurface {
    pub fn with_detail(mut self, detail: Option<Handle<Image>>) -> Self {
        self.detail = detail;
        self
    }

    /// Draws a block's land alone, as a model of it does.
    pub fn leave_out_water(&mut self) {
        self.water.y = -1.0;
    }
}

impl MaterialExtension for WaterSurface {
    fn fragment_shader() -> ShaderRef {
        "embedded://rust_bw1/land_surface.wesl".into()
    }
}

pub struct LandEnvironmentPlugin;

impl Plugin for LandEnvironmentPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "land_surface.wesl");
        app.add_plugins(MaterialPlugin::<LandSurface>::default())
            .init_resource::<GlobalAmbientLight>()
            .init_resource::<SkyMood>()
            .add_systems(Startup, |mut commands: Commands| {
                commands.spawn((
                    Sun,
                    DirectionalLight {
                        shadow_maps_enabled: true,
                        ..default()
                    },
                    CascadeShadowConfigBuilder {
                        first_cascade_far_bound: 55.0,
                        maximum_distance: 1_100.0,
                        overlap_proportion: 0.28,
                        ..default()
                    }
                    .build(),
                ));
            })
            .add_systems(
                Update,
                (update_clock, update_lighting, spawn_sky, paint_sky)
                    .chain()
                    .run_if(resource_exists::<SceneClock>),
            )
            .add_systems(
                PostUpdate,
                follow_camera.before(TransformSystems::Propagate),
            );
    }
}

#[derive(Resource)]
pub struct SceneClock {
    hour: f32,
    wave_seconds: f32,
    running: bool,
    capture: bool,
}

impl SceneClock {
    pub fn interactive() -> Self {
        Self {
            hour: 10.0,
            wave_seconds: 0.0,
            running: true,
            capture: false,
        }
    }

    pub fn capture(hour: f32, wave_seconds: f32) -> Self {
        Self {
            hour,
            wave_seconds,
            running: false,
            capture: true,
        }
    }

    /// Follows a clock kept elsewhere, such as a campaign's.
    pub fn follow(&mut self, hour: f32) {
        self.hour = hour.rem_euclid(24.0);
        self.running = false;
    }

    fn lighting(&self) -> Lighting {
        let [day, dusk, night] = sky_weights(self.hour);
        let angle = (self.hour - 6.0) * std::f32::consts::TAU / 24.0;
        let elevation = day * angle.sin().max(0.6) + dusk * 0.18 - night * 0.4;
        Lighting {
            direction: Vec3::new(angle.cos(), elevation, 0.44).normalize(),
            elevation,
            daylight: day + dusk * 0.35,
            twilight: dusk,
        }
    }
}

/// The hours from midnight at which the original's sky is last night, first
/// and last dusk, and first day; the evening mirrors them. They are the knots
/// runblack.exe stretches a script's hour by.
const SKY_HOURS: [f32; 4] = [3.5, 7.5, 8.0, 8.5];

/// How much of the day, dusk and night skies show at `hour`.
fn sky_weights(hour: f32) -> [f32; 3] {
    let hour = hour.rem_euclid(24.0);
    let from_midnight = hour.min(24.0 - hour);
    let [night_ends, dusk_starts, dusk_ends, day_starts] = SKY_HOURS;
    let after_night = smoothstep(night_ends, dusk_starts, from_midnight);
    let day = smoothstep(dusk_ends, day_starts, from_midnight);
    [day, after_night - day, 1.0 - after_night]
}

struct Lighting {
    direction: Vec3,
    elevation: f32,
    daylight: f32,
    twilight: f32,
}

fn smoothstep(a: f32, b: f32, value: f32) -> f32 {
    let t = ((value - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[derive(Component)]
struct Sun;

fn update_clock(time: Res<Time>, keys: Res<ButtonInput<KeyCode>>, mut clock: ResMut<SceneClock>) {
    if clock.capture {
        return;
    }
    clock.wave_seconds += time.delta_secs();
    if keys.just_pressed(KeyCode::Space) {
        clock.running = !clock.running;
    }
    if clock.running {
        clock.hour += 24.0 * time.delta_secs() / 360.0;
    }
    if keys.just_pressed(KeyCode::Digit1) {
        clock.hour = 7.7;
    }
    if keys.just_pressed(KeyCode::Digit2) {
        clock.hour = 12.0;
    }
    if keys.just_pressed(KeyCode::Digit3) {
        clock.hour = 16.2;
    }
    if keys.just_pressed(KeyCode::Digit4) {
        clock.hour = 0.0;
    }
    clock.hour = clock.hour.rem_euclid(24.0);
}

fn update_lighting(
    clock: Res<SceneClock>,
    mut sun: Single<(&mut DirectionalLight, &mut Transform), With<Sun>>,
    mut ambient: ResMut<GlobalAmbientLight>,
    mut clear: ResMut<ClearColor>,
    mut surfaces: ResMut<Assets<LandSurface>>,
    mut hazes: Query<&mut DistanceFog>,
) {
    if !clock.is_changed() {
        return;
    }
    let light = clock.lighting();
    for mut haze in &mut hazes {
        haze.color = Color::srgba(
            0.05 + 0.66 * light.daylight + 0.2 * light.twilight,
            0.09 + 0.75 * light.daylight,
            0.18 + 0.75 * light.daylight,
            HAZE,
        );
    }
    let (sun, transform) = &mut *sun;
    sun.illuminance = light.elevation.max(0.0).sqrt() * 8_400.0;
    sun.color = Color::srgb(
        1.0,
        1.0 - light.twilight * 0.33,
        1.0 - light.twilight * 0.56,
    );
    **transform = Transform::IDENTITY.looking_to(-light.direction, Vec3::Y);
    // Dusk bathes the original's land in a warm orange.
    let plain = LinearRgba::from(Color::srgb(
        0.38 + 0.49 * light.daylight,
        0.53 + 0.39 * light.daylight,
        0.90 + 0.10 * light.daylight,
    ));
    ambient.color = plain
        .mix(&LinearRgba::from(DUSK_LIGHT), light.twilight)
        .into();
    ambient.brightness =
        450.0 + 300.0 * light.daylight + (DUSK_BRIGHTNESS - 450.0) * light.twilight;
    clear.0 = Color::srgb(
        0.04 + 0.57 * light.daylight + 0.32 * light.twilight,
        0.07 + 0.64 * light.daylight + 0.13 * light.twilight,
        0.16 + 0.67 * light.daylight,
    );
    for (_, material) in surfaces.iter_mut() {
        let waterless = material.extension.water.y < 0.0;
        let detail = material.extension.detail.take();
        material.extension = WaterSurface::new(material.extension.water.y > 0.5, &clock);
        material.extension.detail = detail;
        if waterless {
            material.extension.leave_out_water();
        }
    }
}

/// The colour and strength of the light all round at dusk.
const DUSK_LIGHT: Color = Color::srgb(1.0, 0.69, 0.42);
const DUSK_BRIGHTNESS: f32 = 2_800.0;

/// How much of a far thing the haze hides.
const HAZE: f32 = 0.6;
/// Where the haze starts and where it is thickest, in game units.
const HAZE_SPAN: [f32; 2] = [500.0, 6_000.0];

/// The pale air that fades the original's far sea and land, to go on a
/// camera. The sky stands clear of it.
pub fn haze() -> DistanceFog {
    DistanceFog {
        falloff: FogFalloff::Linear {
            start: HAZE_SPAN[0],
            end: HAZE_SPAN[1],
        },
        ..default()
    }
}

/// The sky's radius: beyond the land, within the camera's far plane.
const SKY_RADIUS: f32 = 9_000.0;
/// How finely the sky's blend between times of day follows the clock.
const SKY_STEPS: f32 = 64.0;
/// How fast the clouds drift round, in radians per second.
const SKY_TURN: f32 = 0.002;

/// The original sky: a dome and its textures for day, dusk and night, from
/// `Data/WeatherSystem`.
#[derive(Resource)]
pub struct Sky {
    dome: Mesh,
    /// Day, dusk and night, as RGB, for a neutral, a good and an evil god.
    times: [[Vec<[f32; 3]>; 3]; 3],
    side: u32,
}

impl Sky {
    pub fn read(install: &Path) -> io::Result<Self> {
        let folder = install.join("Data/WeatherSystem");
        let load = |name: &str| -> io::Result<Vec<[f32; 3]>> {
            let bytes = fs::read(folder.join(name))?;
            // A short header, then 5:5:5 pixels.
            let pixels = bytes.get(16..).unwrap_or_default();
            Ok(pixels
                .chunks_exact(2)
                .map(|pair| {
                    let pixel = u16::from_le_bytes([pair[0], pair[1]]);
                    [10, 5, 0].map(|shift| f32::from(pixel >> shift & 31) * 255.0 / 31.0)
                })
                .collect())
        };
        let set = |names: [&str; 3]| -> io::Result<[Vec<[f32; 3]>; 3]> {
            Ok([load(names[0])?, load(names[1])?, load(names[2])?])
        };
        let times = [
            set([
                "Sky_Ntrl_Day.555",
                "Sky_Ntrl_Dusk.555",
                "Sky_Ntrl_Night.555",
            ])?,
            set([
                "sky_good_day.555",
                "sky_good_dusk.555",
                "sky_good_night.555",
            ])?,
            set([
                "sky_evil_day.555",
                "sky_evil_dusk.555",
                "sky_evil_night.555",
            ])?,
        ];
        let side = times[0][0].len().isqrt();
        if side == 0 || times.iter().flatten().any(|t| t.len() != side * side) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "sky textures are not square and alike",
            ));
        }
        Ok(Self {
            dome: read_dome(&fs::read(folder.join("sky.l3d"))?)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid sky model"))?,
            times,
            side: side as u32,
        })
    }

    /// The sky with `weights` of day, dusk and night, over a god of
    /// `alignment` from -1 (evil) to 1 (good).
    fn image(&self, weights: [f32; 3], alignment: f32) -> Image {
        let mut pixels = Vec::with_capacity(self.times[0][0].len() * 4);
        let [neutral, good, evil] = &self.times;
        let leaning = if alignment > 0.0 { good } else { evil };
        let share = alignment.abs().min(1.0);
        for texel in 0..neutral[0].len() {
            for c in 0..3 {
                let mixed: f32 = (0..3)
                    .map(|time| {
                        let plain = neutral[time][texel][c];
                        (plain + (leaning[time][texel][c] - plain) * share) * weights[time]
                    })
                    .sum();
                pixels.push(mixed.round().min(255.0) as u8);
            }
            pixels.push(255);
        }
        let mut image = Image::new(
            Extent3d {
                width: self.side,
                height: self.side,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            pixels,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        );
        image.sampler = ImageSampler::linear();
        image
    }
}

/// The mesh of the sky's L3D model, which is a single textured primitive.
fn read_dome(bytes: &[u8]) -> Option<Mesh> {
    let word = |at: usize| -> Option<usize> {
        Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize)
    };
    let submesh = word(word(16)?)?;
    let primitive = word(word(submesh + 8)?)?;
    let (count, start) = (word(primitive + 16)?, word(primitive + 20)?);
    let (faces, first) = (word(primitive + 24)?, word(primitive + 28)?);
    let mut positions = Vec::new();
    let mut uvs = Vec::new();
    for vertex in bytes.get(start..start + count * 32)?.chunks_exact(32) {
        let read = |at: usize| f32::from_le_bytes(vertex[at..at + 4].try_into().unwrap());
        let place = Vec3::new(read(0), read(4), -read(8));
        positions.push(place.to_array());
        uvs.push([read(12), read(16)]);
    }
    let radius = positions
        .iter()
        .map(|p| Vec3::from_array(*p).length())
        .fold(1.0, f32::max);
    for place in &mut positions {
        *place = place.map(|v| v * SKY_RADIUS / radius);
    }
    let indices: Vec<u16> = bytes
        .get(first..first + faces * 6)?
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    if indices.iter().any(|&i| usize::from(i) >= positions.len()) {
        return None;
    }
    let normals = vec![[0.0, 1.0, 0.0]; positions.len()];
    Some(
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
        .with_inserted_indices(Indices::U16(indices)),
    )
}

#[derive(Component)]
struct SkyDome {
    texture: Handle<Image>,
    painted: ([f32; 3], f32),
}

/// How good the sky's god is, from -1 (evil) to 1 (good).
#[derive(Resource, Default)]
pub struct SkyMood(pub f32);

fn spawn_sky(
    mut commands: Commands,
    sky: Option<Res<Sky>>,
    domes: Query<(), With<SkyDome>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let Some(sky) = sky else {
        return;
    };
    if !domes.is_empty() {
        return;
    }
    let weights = [1.0, 0.0, 0.0];
    let texture = images.add(sky.image(weights, 0.0));
    commands.spawn((
        Mesh3d(meshes.add(sky.dome.clone())),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color_texture: Some(texture.clone()),
            unlit: true,
            cull_mode: None,
            fog_enabled: false,
            ..default()
        })),
        SkyDome {
            texture,
            painted: (weights, 0.0),
        },
        NotShadowCaster,
        NoFrustumCulling,
    ));
}

/// Blends the sky for the time of day.
fn paint_sky(
    clock: Res<SceneClock>,
    sky: Option<Res<Sky>>,
    mood: Res<SkyMood>,
    mut domes: Query<(&mut SkyDome, &MeshMaterial3d<StandardMaterial>)>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let Some(sky) = sky else {
        return;
    };
    let step = |value: f32| (value * SKY_STEPS).round() / SKY_STEPS;
    let [day, dusk, _] = sky_weights(clock.hour).map(step);
    let weights = [day, dusk, (1.0 - day - dusk).max(0.0)];
    for (mut dome, material) in &mut domes {
        let painted = (weights, step(mood.0));
        if dome.painted == painted {
            continue;
        }
        dome.painted = painted;
        let _ = images.insert(dome.texture.id(), sky.image(weights, painted.1));
        // Touch the material so that it takes up the new texture.
        let _ = materials.get_mut(&material.0);
    }
}

fn follow_camera(
    clock: Option<Res<SceneClock>>,
    camera: Query<&Transform, (With<Camera3d>, Without<SkyDome>)>,
    mut domes: Query<&mut Transform, With<SkyDome>>,
) {
    let (Some(clock), Ok(camera)) = (clock, camera.single()) else {
        return;
    };
    for mut dome in &mut domes {
        dome.translation = camera.translation;
        dome.rotation = Quat::from_rotation_y(clock.wave_seconds * SKY_TURN);
    }
}

#[cfg(test)]
mod sky_tests {
    use super::sky_weights;

    #[test]
    fn the_sky_turns_at_the_original_hours() {
        assert_eq!(sky_weights(12.0), [1.0, 0.0, 0.0]);
        assert_eq!(sky_weights(7.75), [0.0, 1.0, 0.0]);
        assert_eq!(sky_weights(16.25), [0.0, 1.0, 0.0]);
        assert_eq!(sky_weights(0.0), [0.0, 0.0, 1.0]);
    }
}

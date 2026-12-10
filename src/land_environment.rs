use bevy::{
    asset::embedded_asset,
    light::CascadeShadowConfigBuilder,
    pbr::{ExtendedMaterial, MaterialExtension, MaterialPlugin},
    prelude::*,
    render::render_resource::AsBindGroup,
    shader::ShaderRef,
};

pub type LandSurface = ExtendedMaterial<StandardMaterial, WaterSurface>;

#[derive(Asset, AsBindGroup, Reflect, Debug, Clone)]
pub struct WaterSurface {
    #[uniform(100)]
    water: Vec4,
    #[uniform(100)]
    sun: Vec4,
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
        }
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
            .add_systems(Update, (update_clock, update_lighting).chain());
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

    fn lighting(&self) -> Lighting {
        let angle = (self.hour - 6.0) * std::f32::consts::TAU / 24.0;
        let elevation = angle.sin();
        Lighting {
            direction: Vec3::new(angle.cos(), elevation, 0.44).normalize(),
            elevation,
            daylight: smoothstep(-0.15, 0.45, elevation),
            twilight: 1.0 - smoothstep(0.01, 0.42, elevation.abs()),
        }
    }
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
        clock.hour = 6.5;
    }
    if keys.just_pressed(KeyCode::Digit2) {
        clock.hour = 12.0;
    }
    if keys.just_pressed(KeyCode::Digit3) {
        clock.hour = 18.1;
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
) {
    if !clock.is_changed() {
        return;
    }
    let light = clock.lighting();
    let (sun, transform) = &mut *sun;
    sun.illuminance = light.elevation.max(0.0).sqrt() * 8_400.0;
    sun.color = Color::srgb(
        1.0,
        1.0 - light.twilight * 0.33,
        1.0 - light.twilight * 0.56,
    );
    **transform = Transform::IDENTITY.looking_to(-light.direction, Vec3::Y);
    ambient.color = Color::srgb(
        0.38 + 0.49 * light.daylight + 0.12 * light.twilight,
        0.53 + 0.39 * light.daylight,
        0.90 + 0.10 * light.daylight - 0.17 * light.twilight,
    );
    ambient.brightness = 450.0 + 300.0 * light.daylight + 780.0 * light.twilight;
    clear.0 = Color::srgb(
        0.04 + 0.57 * light.daylight + 0.32 * light.twilight,
        0.07 + 0.64 * light.daylight + 0.13 * light.twilight,
        0.16 + 0.67 * light.daylight,
    );
    for (_, material) in surfaces.iter_mut() {
        material.extension = WaterSurface::new(material.extension.water.y > 0.5, &clock);
    }
}

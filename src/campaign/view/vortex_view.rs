//! The vortexes between lands: a glowing pit lying on the land with a crown
//! of light flaring out of it, as `SF_LandscapeVortexInBefore` has them.
//!
//! That file draws two surfaces of revolution, whose textures, speeds and
//! colours are used here. Their shapes are the original program's, so the
//! pit and the crown are shaped by eye from pictures of it.

use std::{collections::HashMap, f32::consts::TAU};

use bevy::{
    asset::RenderAssetUsages,
    image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor},
    light::{NotShadowCaster, NotShadowReceiver},
    math::Affine2,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

use super::{Game, ObjectType};
use crate::{land_view::world_position, spell_effects::read_texture};

const PIT: &str = ".\\Data\\Textures\\S_Teleport_Vortex_Texture01.raw";
const CROWN: &str = ".\\Data\\Textures\\S_Teleport_Vortex_Texture.raw";
/// The pit's radius in game units.
const RADIUS: f32 = 20.0;
/// How high the crown's light flares, and how much wider it ends.
const CROWN_HEIGHT: f32 = 30.0;
const CROWN_FLARE: f32 = 0.8;
/// How far above the land the pit and the crown's foot lie.
const LIFT: f32 = 1.2;
/// How many times each texture goes round.
const REPEATS: f32 = 2.0;
/// How fast each texture slides round, in repeats per second.
const PIT_SPEED: f32 = -0.2;
const CROWN_SPEED: f32 = 0.3;
const SEGMENTS: usize = 48;
const RINGS: usize = 7;

#[derive(Default)]
pub(super) struct Vortices {
    materials: Option<[Handle<StandardMaterial>; 2]>,
    shown: HashMap<u32, [Entity; 2]>,
    land: String,
}

fn material(
    game: &Game,
    name: &str,
    additive: bool,
    images: &mut Assets<Image>,
    materials: &mut Assets<StandardMaterial>,
) -> Option<Handle<StandardMaterial>> {
    let (side, mut pixels) = read_texture(&game.install, name)
        .map_err(|error| eprintln!("Vortex texture unavailable: {error}"))
        .ok()?;
    for pixel in pixels.chunks_exact_mut(4) {
        // Added light keeps only what the alpha lets through; the pit is
        // solid.
        let alpha = if additive { u32::from(pixel[3]) } else { 255 };
        for channel in &mut pixel[..3] {
            *channel = (u32::from(*channel) * alpha / 255) as u8;
        }
        pixel[3] = 255;
    }
    let mut image = Image::new(
        Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    // Round the circle it repeats; out from the centre it must not.
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        ..ImageSamplerDescriptor::linear()
    });
    Some(materials.add(StandardMaterial {
        base_color_texture: Some(images.add(image)),
        alpha_mode: if additive {
            AlphaMode::Add
        } else {
            AlphaMode::Opaque
        },
        unlit: true,
        double_sided: true,
        cull_mode: None,
        ..default()
    }))
}

/// A surface of rings about `centre`, each ring's radius, height above the
/// land under it and texture row given by `shape` from 0 to 1.
fn surface(
    centre: Vec3,
    height: &dyn Fn(f32, f32) -> f32,
    shape: impl Fn(f32) -> (f32, f32, f32),
) -> Mesh {
    let mut positions = Vec::new();
    let mut uvs = Vec::new();
    let mut indices = Vec::new();
    for ring in 0..=RINGS {
        let (radius, above, row) = shape(ring as f32 / RINGS as f32);
        for segment in 0..=SEGMENTS {
            let turn = segment as f32 / SEGMENTS as f32;
            let (sin, cos) = (turn * TAU).sin_cos();
            let (x, z) = (centre.x + cos * radius, centre.z + sin * radius);
            positions.push(world_position([x, height(x, z) + above, z]).to_array());
            uvs.push([turn * REPEATS, row]);
        }
    }
    let stride = (SEGMENTS + 1) as u32;
    for ring in 0..RINGS as u32 {
        for segment in 0..SEGMENTS as u32 {
            let a = ring * stride + segment;
            let b = a + stride;
            indices.extend([a, b, a + 1, a + 1, b, b + 1]);
        }
    }
    let normals = vec![[0.0, 1.0, 0.0]; positions.len()];
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_indices(Indices::U32(indices))
}

/// Draws every vortex the land has, and keeps them turning.
pub(super) fn draw_vortices(
    mut commands: Commands,
    game: Res<Game>,
    mut vortices: Local<Vortices>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    let world = game.campaign.world();
    if vortices.land != world.land_name {
        vortices.land = world.land_name.clone();
        for entity in vortices.shown.drain().flat_map(|(_, parts)| parts) {
            commands.entity(entity).despawn();
        }
    }
    let wanted: HashMap<u32, Vec3> = world
        .objects
        .values()
        .filter(|o| o.alive && o.kind == ObjectType::Vortex)
        .map(|o| (o.id, o.position))
        .collect();
    vortices.shown.retain(|id, parts| {
        let keep = wanted.contains_key(id);
        if !keep {
            for entity in parts {
                commands.entity(*entity).despawn();
            }
        }
        keep
    });
    if wanted.is_empty() {
        return;
    }
    if vortices.materials.is_none() {
        let pit = material(&game, PIT, false, &mut images, &mut materials);
        let crown = material(&game, CROWN, true, &mut images, &mut materials);
        vortices.materials = pit.zip(crown).map(|(pit, crown)| [pit, crown]);
    }
    let Some(handles) = vortices.materials.clone() else {
        return;
    };
    // The textures run from white at the foot to black at the top.
    for (handle, speed) in handles.iter().zip([PIT_SPEED, CROWN_SPEED]) {
        if let Some(mut material) = materials.get_mut(handle) {
            let slid = (world.time as f32 * speed).fract();
            material.uv_transform = Affine2::from_translation(Vec2::new(slid, 0.0));
        }
    }
    let height = |x: f32, z: f32| world.height(x, z);
    for (id, centre) in wanted {
        vortices.shown.entry(id).or_insert_with(|| {
            let pit = surface(centre, &height, |t| {
                (RADIUS * t.max(0.02), LIFT, 0.4 + 0.58 * t)
            });
            let crown = surface(centre, &height, |t| {
                (
                    RADIUS * (1.0 + CROWN_FLARE * t),
                    LIFT + CROWN_HEIGHT * t,
                    0.98 - 0.9 * t,
                )
            });
            let mut spawn = |mesh: Mesh, material: &Handle<StandardMaterial>| {
                commands
                    .spawn((
                        Mesh3d(meshes.add(mesh)),
                        MeshMaterial3d(material.clone()),
                        NotShadowCaster,
                        NotShadowReceiver,
                    ))
                    .id()
            };
            [spawn(pit, &handles[0]), spawn(crown, &handles[1])]
        });
    }
}

//! Footprints: the textures a model paints on the ground beneath it, such as
//! the worn earth around a house. Some models, such as the base of the
//! singing stones, are nothing but their footprint.

use std::{io, sync::Arc};

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

use super::{invalid, read_rgba4444, section, word};
use crate::legacy::Landscape;

/// Set in an L3D header when the model has a footprint.
const HAS_FOOTPRINT: usize = 0x8000;
/// The header field holding the footprint block's offset.
const FOOTPRINT_OFFSET: usize = 72;
/// How far above the terrain a footprint is drawn.
const LIFT: f32 = 0.08;
/// The longest edge of a draped triangle, so that it follows the ground.
const DRAPE_STEP: f32 = 2.5;
/// How far a model moves before its footprint is laid down again.
const MOVED: f32 = 0.1;

/// A model's footprint, as read from its file.
pub struct FootprintData {
    image: Image,
    /// Each corner: where it lies around the model and its texture position.
    triangles: Vec<[(Vec2, Vec2); 3]>,
}

impl FootprintData {
    /// Reads the footprint of an L3D model, if it has one.
    pub fn read(model: &[u8]) -> io::Result<Option<Self>> {
        if word(model, 4)? & HAS_FOOTPRINT == 0 {
            return Ok(None);
        }
        let start = word(model, FOOTPRINT_OFFSET)?;
        // The block's header: entry count, two offsets, texture size.
        let header = section(model, start, 1, 24)?;
        let (count, width, height) = (word(header, 0)?, word(header, 12)?, word(header, 16)?);
        if count == 0 {
            return Ok(None);
        }
        if !(1..=1024).contains(&width) || !(1..=1024).contains(&height) {
            return Err(invalid("invalid footprint texture size"));
        }
        // Only the first entry; no model in the game has more.
        let entry = section(model, start + 24, 1, 12)?;
        let triangle_count = word(entry, 8)?;
        let records = section(model, start + 36, triangle_count, 48)?;
        let pixels = section(model, start + 36 + triangle_count * 48, width * height, 2)?;
        let size = Vec2::new(width as f32, height as f32);
        let triangles = records
            .chunks_exact(48)
            .map(|record| {
                let float = |at: usize| f32::from_le_bytes(record[at..at + 4].try_into().unwrap());
                std::array::from_fn(|corner| {
                    let place = corner * 8;
                    let texture = 24 + corner * 8;
                    (
                        // Model Z is reflected, as for the vertices.
                        Vec2::new(float(place), -float(place + 4)),
                        Vec2::new(float(texture), float(texture + 4)) / size,
                    )
                })
            })
            .collect();
        Ok(Some(Self {
            image: read_rgba4444(pixels, width as u32, height as u32),
            triangles,
        }))
    }

    pub fn upload(
        self,
        images: &mut Assets<Image>,
        materials: &mut Assets<StandardMaterial>,
    ) -> Footprint {
        Footprint(
            Arc::new(Painted {
                material: materials.add(StandardMaterial {
                    base_color_texture: Some(images.add(self.image)),
                    alpha_mode: AlphaMode::Blend,
                    perceptual_roughness: 1.0,
                    reflectance: 0.0,
                    cull_mode: None,
                    double_sided: true,
                    depth_bias: 4.0,
                    ..default()
                }),
                triangles: self.triangles,
            }),
            1.0,
        )
    }
}

struct Painted {
    material: Handle<StandardMaterial>,
    triangles: Vec<[(Vec2, Vec2); 3]>,
}

/// Paints its model's footprint on the ground beneath the entity, at the
/// given size relative to the entity.
#[derive(Component, Clone)]
pub struct Footprint(Arc<Painted>, f32);

impl Footprint {
    /// A soft round shadow, reaching `radius` from its owner's middle.
    pub fn shadow(
        radius: f32,
        images: &mut Assets<Image>,
        materials: &mut Assets<StandardMaterial>,
    ) -> Self {
        const SIDE: u32 = 32;
        const DARKEST: f32 = 190.0;
        let pixels = (0..SIDE * SIDE)
            .flat_map(|i| {
                let at = Vec2::new((i % SIDE) as f32, (i / SIDE) as f32);
                let from_middle = (at + 0.5).distance(Vec2::splat(SIDE as f32 / 2.0));
                // Dark well out from the middle, then softly to nothing.
                let shade = ((1.0 - from_middle * 2.0 / SIDE as f32) * 2.0).clamp(0.0, 1.0);
                [0, 0, 0, (shade * DARKEST) as u8]
            })
            .collect();
        let image = Image::new(
            Extent3d {
                width: SIDE,
                height: SIDE,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            pixels,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        );
        let corner = |x: f32, z: f32| (Vec2::new(x, z) * radius, Vec2::new(x + 1.0, z + 1.0) / 2.0);
        let [a, b, c, d] = [
            corner(-1.0, -1.0),
            corner(1.0, -1.0),
            corner(1.0, 1.0),
            corner(-1.0, 1.0),
        ];
        let painted = Painted {
            material: materials.add(StandardMaterial {
                base_color_texture: Some(images.add(image)),
                alpha_mode: AlphaMode::Blend,
                unlit: true,
                cull_mode: None,
                double_sided: true,
                depth_bias: 4.0,
                ..default()
            }),
            triangles: vec![[a, b, c], [a, c, d]],
        };
        Self(Arc::new(painted), 1.0)
    }

    /// The same footprint drawn `scale` times as large.
    pub fn scaled(&self, scale: f32) -> Self {
        Self(self.0.clone(), self.1 * scale)
    }
}

/// The footprint laid down for an entity and where it stood then.
#[derive(Component)]
struct Painting {
    decal: Entity,
    at: Vec3,
}

/// A footprint on the ground, painted for `owner`.
#[derive(Component)]
struct Decal {
    owner: Entity,
}

/// The land footprints are painted on.
#[derive(Resource)]
pub struct Ground(pub Arc<Landscape>);

impl Ground {
    fn height(&self, x: f32, z: f32) -> f32 {
        self.0.height_at(x, -z).unwrap_or(0.0)
    }
}

pub struct FootprintPlugin;

impl Plugin for FootprintPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PostUpdate,
            (lift_footprints, paint_footprints)
                .chain()
                .run_if(resource_exists::<Ground>),
        );
    }
}

/// Removes footprints whose owners are gone, hidden or have moved.
fn lift_footprints(
    mut commands: Commands,
    decals: Query<(Entity, &Decal)>,
    owners: Query<(&Transform, &Visibility, &Painting)>,
) {
    for (entity, decal) in &decals {
        let stays = owners
            .get(decal.owner)
            .is_ok_and(|(at, visibility, painting)| {
                painting.decal == entity
                    && *visibility != Visibility::Hidden
                    && at.translation.distance(painting.at) <= MOVED
            });
        if !stays {
            commands.entity(entity).despawn();
            if let Ok(mut owner) = commands.get_entity(decal.owner) {
                owner.try_remove::<Painting>();
            }
        }
    }
}

fn paint_footprints(
    mut commands: Commands,
    ground: Res<Ground>,
    mut meshes: ResMut<Assets<Mesh>>,
    owners: Query<(Entity, &Footprint, &Transform, &Visibility), Without<Painting>>,
) {
    for (owner, footprint, transform, visibility) in &owners {
        let at = transform.translation;
        // A model held in the air leaves no mark.
        if *visibility == Visibility::Hidden || at.y - ground.height(at.x, at.z) > 3.0 {
            continue;
        }
        let decal = commands
            .spawn((
                Mesh3d(meshes.add(drape(footprint, transform, &ground))),
                MeshMaterial3d(footprint.0.material.clone()),
                Decal { owner },
                bevy::light::NotShadowCaster,
            ))
            .id();
        commands.entity(owner).try_insert(Painting { decal, at });
    }
}

/// A mesh of the footprint's triangles laid over the ground, in world space.
fn drape(footprint: &Footprint, transform: &Transform, ground: &Ground) -> Mesh {
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    for triangle in &footprint.0.triangles {
        let corners = triangle.map(|(place, uv)| {
            let place = place * footprint.1;
            let world = transform.transform_point(Vec3::new(place.x, 0.0, place.y));
            (world.xz(), uv)
        });
        let [(a, ua), (b, ub), (c, uc)] = corners;
        let longest = a.distance(b).max(b.distance(c)).max(c.distance(a));
        let steps = ((longest / DRAPE_STEP).ceil() as u32).clamp(1, 32);
        let first = positions.len() as u32;
        // Rows of points between the first corner and the opposite edge.
        for row in 0..=steps {
            for column in 0..=row {
                let along = row as f32 / steps as f32;
                let across = if row == 0 {
                    0.0
                } else {
                    column as f32 / row as f32
                };
                let place = a.lerp(b.lerp(c, across), along);
                let uv = ua.lerp(ub.lerp(uc, across), along);
                let height = |dx: f32, dz: f32| ground.height(place.x + dx, place.y + dz);
                positions.push([place.x, height(0.0, 0.0) + LIFT, place.y]);
                let normal = Vec3::new(
                    height(-1.0, 0.0) - height(1.0, 0.0),
                    2.0,
                    height(0.0, -1.0) - height(0.0, 1.0),
                );
                normals.push(normal.normalize().to_array());
                uvs.push(uv.to_array());
            }
        }
        for row in 0..steps {
            let top = first + row * (row + 1) / 2;
            let bottom = first + (row + 1) * (row + 2) / 2;
            for column in 0..=row {
                indices.extend([top + column, bottom + column, bottom + column + 1]);
                if column < row {
                    indices.extend([top + column, bottom + column + 1, top + column + 1]);
                }
            }
        }
    }
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_indices(Indices::U32(indices))
}

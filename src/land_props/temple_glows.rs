//! The temple's lights, and the flames of its candles and braziers.
//!
//! `Data/Citadel/engine/main.glw` lists the hall's lights: a record length,
//! then one record each of a kind, a colour, a place in the hall's frame
//! and, further on, a name. Those named for candles and tripods are where
//! flames burn. The colours there are those of the light the flames throw,
//! mostly too dim to be a flame's own, and the file gives no sprite: each is
//! drawn as one of the soft dots of `S_VolLight3` in a warm orange, at a
//! size chosen by eye.

use std::{fs, io, path::Path};

use bevy::{
    asset::RenderAssetUsages,
    light::{NotShadowCaster, NotShadowReceiver},
    mesh::VertexAttributeValues,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

use super::{invalid, section, word};

const GLOWS: &str = "Data/Citadel/engine/main.glw";
const SHEET: &str = "Data/Textures/S_VolLight3.raw";
const SHEET_SIDE: usize = 256;
/// The corner and side of one dot on the sheet, in texels.
const DOT: (usize, usize, usize) = (70, 90, 24);
/// Where a record's name starts, and how long it may be.
const NAME: (usize, usize) = (124, 32);
/// Each kind of flame by the start of its name, and how wide it shows.
const FLAMES: [(&str, f32); 2] = [("candle", 2.0), ("tripod", 4.0)];
const FLAME: Color = Color::srgb(1.0, 0.65, 0.2);

/// A quad that is turned to face the camera.
#[derive(Component)]
pub struct Glow;

struct Flame {
    position: Vec3,
    width: f32,
}

/// The light the hall has with no lamp near.
const AMBIENT: Vec3 = Vec3::new(0.018, 0.018, 0.022);
/// How far below the hall's floor the darkness under it lies.
const UNDERSIDE: f32 = -40.0;
/// How strongly the lamps light it. The file gives no reach or strength, so
/// these are judged by eye from the original's hall.
const STRENGTH: f32 = 0.11;

struct Lamp {
    position: Vec3,
    colour: Vec3,
    /// How far off its light has fallen to half.
    reach: f32,
    /// The way a spot points.
    aim: Option<Vec3>,
}

impl Lamp {
    /// What the lamp adds to a surface at `point` facing along `normal`.
    fn on(&self, point: Vec3, normal: Vec3) -> Vec3 {
        let to = self.position - point;
        let distance = to.length().max(0.01);
        // Faces are drawn from both sides, so either may be lit.
        let facing = 0.3 + 0.7 * normal.dot(to / distance).abs();
        let beam = self.aim.map_or(1.0, |aim| {
            let along = aim.dot(-to / distance);
            ((along - 0.7) / 0.2).clamp(0.0, 1.0)
        });
        self.colour * facing * beam / (1.0 + (distance / self.reach).powi(2))
    }
}

fn lamps(bytes: &[u8]) -> io::Result<Vec<Lamp>> {
    let stride = word(bytes, 0)?;
    if stride < NAME.0 + NAME.1 {
        return Err(invalid("invalid temple light records"));
    }
    let mut lamps = Vec::new();
    for record in bytes[4..].chunks_exact(stride) {
        let name = section(record, NAME.0, NAME.1, 1)?;
        // The sun's place is outside the hall.
        if name.starts_with(b"SUN") {
            continue;
        }
        let float = |at: usize| f32::from_le_bytes(record[at..at + 4].try_into().unwrap());
        let point = |at: usize| Vec3::new(float(at), float(at + 4), -float(at + 8));
        let position = point(16);
        let reach = if name.starts_with(b"candle") {
            2.5
        } else if name.starts_with(b"tripod") {
            5.0
        } else {
            14.0
        };
        lamps.push(Lamp {
            position,
            colour: Vec3::new(float(4), float(8), float(12)),
            reach,
            aim: (word(record, 0)? == 1).then(|| (point(28) - position).normalize_or_zero()),
        });
    }
    Ok(lamps)
}

/// Gives each of `mesh`'s vertices the light that falls on it.
fn light(mesh: &mut Mesh, lamps: &[Lamp]) {
    let (Some(VertexAttributeValues::Float32x3(positions)), Some(normals)) = (
        mesh.attribute(Mesh::ATTRIBUTE_POSITION),
        mesh.attribute(Mesh::ATTRIBUTE_NORMAL),
    ) else {
        return;
    };
    let VertexAttributeValues::Float32x3(normals) = normals else {
        return;
    };
    let colours: Vec<[f32; 4]> = positions
        .iter()
        .zip(normals)
        .map(|(position, normal)| {
            let (point, normal) = (Vec3::from(*position), Vec3::from(*normal));
            let lit: Vec3 = lamps.iter().map(|lamp| lamp.on(point, normal)).sum();
            let colour = AMBIENT + lit * STRENGTH;
            [colour.x.min(1.2), colour.y.min(1.2), colour.z.min(1.2), 1.0]
        })
        .collect();
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colours);
}

/// Lights the hall's meshes as its lamps have them.
pub(super) fn light_hall<'a>(
    install: &Path,
    parts: impl Iterator<Item = &'a mut Mesh>,
) -> io::Result<()> {
    let lamps = lamps(&fs::read(install.join(GLOWS))?)?;
    for mesh in parts {
        light(mesh, &lamps);
    }
    Ok(())
}

fn flames(bytes: &[u8]) -> io::Result<Vec<Flame>> {
    let stride = word(bytes, 0)?;
    if stride < NAME.0 + NAME.1 {
        return Err(invalid("invalid temple light records"));
    }
    let mut flames = Vec::new();
    for record in bytes[4..].chunks_exact(stride) {
        let name = section(record, NAME.0, NAME.1, 1)?;
        let Some((_, width)) = FLAMES
            .iter()
            .find(|(stem, _)| name.starts_with(stem.as_bytes()))
        else {
            continue;
        };
        let float = |at: usize| f32::from_le_bytes(record[at..at + 4].try_into().unwrap());
        flames.push(Flame {
            position: Vec3::new(float(16), float(20), -float(24)),
            width: *width,
        });
    }
    Ok(flames)
}

fn dot(sheet: &[u8]) -> io::Result<Image> {
    let (left, top, side) = DOT;
    let mut pixels = Vec::with_capacity(side * side * 4);
    for y in top..top + side {
        for x in left..left + side {
            let rgb = section(sheet, (y * SHEET_SIDE + x) * 3, 3, 1)?;
            pixels.extend([rgb[0], rgb[1], rgb[2], 255]);
        }
    }
    Ok(Image::new(
        Extent3d {
            width: side as u32,
            height: side as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    ))
}

/// Hangs the hall's flames on `hall`.
pub(super) fn spawn(
    install: &Path,
    commands: &mut Commands,
    hall: Entity,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    images: &mut Assets<Image>,
) -> io::Result<()> {
    let texture = images.add(dot(&fs::read(install.join(SHEET))?)?);
    let quad = meshes.add(Rectangle::new(1.0, 1.0));
    let material = materials.add(StandardMaterial {
        base_color: FLAME,
        base_color_texture: Some(texture),
        alpha_mode: AlphaMode::Add,
        unlit: true,
        ..default()
    });
    // The floor and the water are seen through, and what lies under them is
    // dark rather than the sky.
    commands.spawn((
        Mesh3d(meshes.add(Plane3d::new(Vec3::Y, Vec2::splat(300.0)))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.02, 0.03, 0.03),
            unlit: true,
            ..default()
        })),
        Transform::from_xyz(0.0, UNDERSIDE, 0.0),
        NotShadowCaster,
        NotShadowReceiver,
        ChildOf(hall),
    ));
    for flame in flames(&fs::read(install.join(GLOWS))?)? {
        commands.spawn((
            Mesh3d(quad.clone()),
            MeshMaterial3d(material.clone()),
            Transform::from_translation(flame.position).with_scale(Vec3::splat(flame.width)),
            Glow,
            NotShadowCaster,
            NotShadowReceiver,
            ChildOf(hall),
        ));
    }
    Ok(())
}

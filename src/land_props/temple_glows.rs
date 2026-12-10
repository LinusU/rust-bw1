//! The flames of the temple's candles and braziers.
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

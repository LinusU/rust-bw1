use std::{
    fs,
    io::{self, Read},
    path::Path,
};

use bevy::prelude::{Image, Quat, Transform, Vec3};
use flate2::read::ZlibDecoder;

use super::{
    ABODE_TABLE, InfoTable, Landscape, Placement, PropKind, TRIBES, abode_record, ground_position,
    invalid, parse_number, read_rgba4444, record_name, section, word,
};

const WORSHIP_SITE_TABLE: InfoTable = InfoTable {
    start: 72_936,
    stride: 336,
    count: TRIBES.len(),
    mesh: 268,
};

pub(super) const CITADEL_EXTERIOR: usize = 0x10000;
pub(super) const WORSHIP_ENCLOSURE: usize = 0x10001;
pub(super) const CITADEL_SKIN: u32 = 0xfc0b7d34;

pub(super) fn arity(command: &str) -> Option<usize> {
    match command {
        "CREATE_CITADEL" => Some(5),
        "CREATE_WORSHIP_SITE" => Some(6),
        "CREATE_SPELL_DISPENSER" => Some(7),
        "CREATE_NEW_TOWN_FIELD" => Some(4),
        "CREATE_TOWN_FISH_FARM" => Some(3),
        _ => None,
    }
}

pub(super) fn placement(
    command: &str,
    values: &[&str],
    info: &[u8],
    land: &Landscape,
) -> io::Result<Option<Placement>> {
    let string = |index: usize| {
        values[index]
            .strip_prefix('"')
            .and_then(|value| value.strip_suffix('"'))
            .ok_or_else(|| invalid("expected a quoted prop value"))
    };
    let number = |index: usize| parse_number(values[index]);
    let player = || {
        const PLAYERS: [&str; 8] = [
            "PLAYER_ONE",
            "PLAYER_TWO",
            "PLAYER_THREE",
            "PLAYER_FOUR",
            "PLAYER_FIVE",
            "PLAYER_SIX",
            "PLAYER_SEVEN",
            "PLAYER_EIGHT",
        ];
        let name = string(2)?;
        PLAYERS
            .iter()
            .position(|player| *player == name)
            .ok_or_else(|| invalid(format!("unknown citadel owner {name}")))
    };

    let (mesh, position, yaw, scale, kind) = match command {
        "CREATE_CITADEL" => (
            CITADEL_EXTERIOR,
            string(0)?,
            number(3)? * 0.001,
            number(4)? * 0.001,
            PropKind::Citadel(player()?),
        ),
        "CREATE_WORSHIP_SITE" => {
            if record_name(WORSHIP_SITE_TABLE.record(info, 0)?)? != "Celtic Worship Site" {
                return Err(invalid(
                    "unsupported Scripts/info.dat worship site table layout",
                ));
            }
            let variant = values[1].parse::<usize>().map_err(io::Error::other)?;
            let record = WORSHIP_SITE_TABLE.record(info, variant)?;
            (
                word(record, WORSHIP_SITE_TABLE.mesh)?,
                string(0)?,
                number(4)? * 0.001,
                number(5)? * 0.001,
                PropKind::WorshipSite(player()?),
            )
        }
        "CREATE_NEW_TOWN_FIELD" => {
            // In the retail abode table, every tribe uses the same wheat patch mesh.
            let record = abode_record(info, "CELTIC_ABODE_FIELD")?;
            (
                word(record, ABODE_TABLE.mesh)?,
                string(1)?,
                number(3)?,
                1.0,
                PropKind::Static,
            )
        }
        "CREATE_SPELL_DISPENSER" => {
            let record = abode_record(info, string(2)?)?;
            (
                word(record, ABODE_TABLE.mesh)?,
                string(1)?,
                number(4)?,
                number(5)?,
                PropKind::Static,
            )
        }
        // FishFarm::Draw is empty. The placement is a source of fish in the simulation.
        "CREATE_TOWN_FISH_FARM" => return Ok(None),
        _ => return Ok(None),
    };

    if scale <= 0.0 {
        return Err(invalid("invalid prop scale"));
    }
    Ok(Some(Placement {
        mesh,
        kind,
        transform: Transform {
            translation: ground_position(land, position)?,
            rotation: Quat::from_rotation_y(yaw),
            scale: Vec3::splat(scale),
        },
    }))
}

pub(super) fn worship_enclosures(
    placements: &mut [Placement],
    mesh: &[u8],
) -> io::Result<Vec<Placement>> {
    let altar = worship_altar_anchor(mesh)?;
    let mut citadels = [None; 8];
    for prop in placements.iter() {
        if let PropKind::Citadel(player) = prop.kind {
            citadels[player] = Some(prop.transform.translation);
        }
    }
    Ok(placements
        .iter_mut()
        .filter_map(|prop| {
            let PropKind::WorshipSite(player) = prop.kind else {
                return None;
            };
            // The enclosure is authored relative to the owning citadel,
            // with the worship site's heading rotating it around the tower.
            let transform = Transform {
                translation: citadels[player]?,
                ..prop.transform
            };
            prop.transform.translation = transform.transform_point(altar);
            Some(Placement {
                mesh: WORSHIP_ENCLOSURE,
                kind: PropKind::Static,
                transform,
            })
        })
        .collect())
}

fn worship_altar_anchor(mesh: &[u8]) -> io::Result<Vec3> {
    // The retail enclosure stores its attachment matrices after the footprint.
    const ALTAR: usize = 8;
    let footprint = word(mesh, 72)?;
    let metrics = footprint + word(mesh, footprint + 8)?;
    let count = word(mesh, metrics + 4)?;
    let offset = word(mesh, metrics + 8)?;
    if ALTAR >= count || offset != metrics + 12 {
        return Err(invalid("missing worship altar attachment"));
    }
    let matrices = section(mesh, offset, count, 48)?;
    let coord = |axis: usize| {
        word(matrices, ALTAR * 48 + 36 + axis * 4).map(|bits| f32::from_bits(bits as u32))
    };
    let anchor = Vec3::new(coord(0)?, coord(1)?, -coord(2)?);
    if !anchor.is_finite() {
        return Err(invalid("invalid worship altar attachment"));
    }
    Ok(anchor)
}

pub(super) fn standalone_model(install: &Path, mesh: usize) -> io::Result<Vec<u8>> {
    let name = if mesh == WORSHIP_ENCLOSURE {
        "B_WORSHIP_l3d.zzz"
    } else {
        // Use the middle growth stage and neutral alignment for the static viewer.
        "b_temple12_l3d.zzz"
    };
    unpack_model(&fs::read(
        install.join("Data/Citadel/OutsideMeshes").join(name),
    )?)
}

/// Inflates a standalone `.zzz` model.
pub(super) fn unpack_model(bytes: &[u8]) -> io::Result<Vec<u8>> {
    // A standalone .zzz file starts with the decompressed byte count, then the zlib stream.
    let size = word(bytes, 0)?;
    let mut mesh = Vec::new();
    ZlibDecoder::new(&bytes[4..])
        .take(size as u64 + 1)
        .read_to_end(&mut mesh)?;
    if mesh.len() != size {
        return Err(invalid("invalid uncompressed citadel model size"));
    }
    Ok(mesh)
}

pub(super) fn citadel_texture(install: &Path) -> io::Result<Image> {
    let bytes = fs::read(install.join("Data/Citadel/OutsideMeshes/neutral0.16B"))?;
    let width = word(&bytes, 4)?;
    let height = word(&bytes, 8)?;
    if width == 0 || height == 0 {
        return Err(invalid("empty citadel texture"));
    }
    let pixels = width
        .checked_mul(height)
        .ok_or_else(|| invalid("invalid citadel texture dimensions"))?;
    Ok(read_rgba4444(
        section(&bytes, 16, pixels, 2)?,
        width as u32,
        height as u32,
    ))
}

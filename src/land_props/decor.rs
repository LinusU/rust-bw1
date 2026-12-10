use std::{f32::consts::PI, io};

use bevy::prelude::{Quat, Transform, Vec3};

use super::{
    InfoTable, Landscape, MOBILE_STATIC_TABLE, Placement, PropKind, ground_position, invalid,
    parse_number, word,
};

const ANIMATED_STATIC_TABLE: InfoTable = InfoTable {
    start: 254614,
    stride: 284,
    count: 16,
    mesh: 264,
};
const MOBILE_OBJECT_TABLE: InfoTable = InfoTable {
    start: 259158,
    stride: 260,
    count: 32,
    mesh: 240,
};
const POT_TABLE: InfoTable = InfoTable {
    start: 285080,
    stride: 308,
    count: 19,
    mesh: 240,
};

const BONFIRE_TYPE: usize = 8;
const STREET_LANTERN_TYPE: i32 = 7;
// The lantern command directly selects ObjectTownLight. The corresponding
// mobile-static info record refers to a mesh with no visible geometry.
const STREET_LANTERN_MESH: usize = 398;

pub(super) fn arity(command: &str) -> Option<usize> {
    match command {
        "CREATE_STREET_LANTERN" => Some(2),
        "CREATE_POT" | "CREATE_BONFIRE" | "CREATE_MOBILEOBJECT" | "CREATE_ANIMATED_STATIC" => {
            Some(4)
        }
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
    let index = |arg: usize| values[arg].parse::<usize>().map_err(io::Error::other);
    let (mesh, rotation, scale) = match command {
        "CREATE_POT" => {
            let amount = values[3].parse::<i32>().map_err(io::Error::other)?;
            if amount <= 0 {
                return Ok(None);
            }
            let record = POT_TABLE.record(info, index(1)?)?;
            (word(record, POT_TABLE.mesh)?, 0.0, 1.0)
        }
        "CREATE_BONFIRE" => (bonfire_mesh(info)?, number(2)?, number(3)?),
        "CREATE_STREET_LANTERN" => {
            let lantern_type = values[1].parse::<i32>().map_err(io::Error::other)?;
            let mesh = if lantern_type == STREET_LANTERN_TYPE {
                STREET_LANTERN_MESH
            } else {
                bonfire_mesh(info)?
            };
            (mesh, PI, 1.0)
        }
        "CREATE_MOBILEOBJECT" => {
            let record = MOBILE_OBJECT_TABLE.record(info, index(1)?)?;
            (
                word(record, MOBILE_OBJECT_TABLE.mesh)?,
                number(2)? * 0.001,
                number(3)? * 0.001,
            )
        }
        "CREATE_ANIMATED_STATIC" => {
            let record = ANIMATED_STATIC_TABLE.record_by_name(info, string(1)?)?;
            (
                word(record, ANIMATED_STATIC_TABLE.mesh)?,
                number(2)? * 0.001,
                number(3)? * 0.001,
            )
        }
        _ => return Ok(None),
    };
    if scale <= 0.0 {
        return Err(invalid("invalid prop scale"));
    }
    Ok(Some(Placement {
        mesh,
        kind: PropKind::Static,
        transform: Transform {
            translation: ground_position(land, string(0)?)?,
            rotation: Quat::from_rotation_y(rotation),
            scale: Vec3::splat(scale),
        },
    }))
}

fn bonfire_mesh(info: &[u8]) -> io::Result<usize> {
    word(
        MOBILE_STATIC_TABLE.record(info, BONFIRE_TYPE)?,
        MOBILE_STATIC_TABLE.mesh,
    )
}

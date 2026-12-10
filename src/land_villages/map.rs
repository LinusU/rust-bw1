use std::{collections::BTreeMap, io};

use bevy::prelude::{Resource, Vec2};

use crate::legacy::Landscape;

#[derive(Resource)]
pub(crate) struct VillageMap {
    pub(super) towns: Vec<TownSite>,
}

pub(super) struct TownSite {
    pub(super) id: usize,
    pub(super) center: Vec2,
    pub(super) depot: Vec2,
    pub(super) fields: Vec<Vec2>,
    pub(super) fishing: Vec<Vec2>,
    pub(super) initial_food: u32,
    pub(super) initial_wood: u32,
}

#[derive(Default)]
struct TownRecords {
    origin: Option<Vec2>,
    center: Option<Vec2>,
    depot: Option<Vec2>,
    fields: Vec<Vec2>,
    fishing: Vec<Vec2>,
    initial_food: u32,
    initial_wood: u32,
}

impl VillageMap {
    pub(crate) fn read(script: &str, land: &Landscape) -> io::Result<Self> {
        let mut records = BTreeMap::new();
        for (index, line) in script.lines().enumerate() {
            add_record(line, land, &mut records)
                .map_err(|error| invalid(format!("village map line {} ({error})", index + 1)))?;
        }

        let towns = records
            .into_iter()
            .map(|(id, records)| {
                let origin = records
                    .origin
                    .ok_or_else(|| invalid(format!("missing CREATE_TOWN for town {id}")))?;
                let center = records.center.unwrap_or(origin);
                Ok(TownSite {
                    id,
                    center,
                    depot: records.depot.unwrap_or(center),
                    fields: records.fields,
                    fishing: records.fishing,
                    initial_food: records.initial_food,
                    initial_wood: records.initial_wood,
                })
            })
            .collect::<io::Result<_>>()?;
        Ok(Self { towns })
    }
}

fn add_record(
    line: &str,
    land: &Landscape,
    towns: &mut BTreeMap<usize, TownRecords>,
) -> io::Result<()> {
    let Some((name, arguments)) = line.trim().split_once('(') else {
        return Ok(());
    };
    let name = name.trim_end();
    let expected = match name {
        "CREATE_TOWN" => 5,
        "CREATE_TOWN_CENTRE" => 6,
        "CREATE_NEW_TOWN_FIELD" => 4,
        "CREATE_TOWN_FISH_FARM" => 3,
        "CREATE_ABODE" => 7,
        _ => return Ok(()),
    };
    let args = split_arguments(arguments, expected)?;
    if name == "CREATE_ABODE" && !quoted(args[2])?.ends_with("_ABODE_STORAGE_PIT") {
        return Ok(());
    }
    let id = args[0].parse().map_err(io::Error::other)?;
    let position = map_position(quoted(args[1])?, land)?;
    let town = towns.entry(id).or_default();
    match name {
        "CREATE_TOWN" => {
            if town.origin.replace(position).is_some() {
                return Err(invalid(format!("duplicate CREATE_TOWN for town {id}")));
            }
        }
        "CREATE_TOWN_CENTRE" => {
            town.center.get_or_insert(position);
        }
        "CREATE_NEW_TOWN_FIELD" => town.fields.push(position),
        "CREATE_TOWN_FISH_FARM" => town.fishing.push(position),
        "CREATE_ABODE" => {
            town.depot.get_or_insert(position);
            add_stock(&mut town.initial_food, args[5])?;
            add_stock(&mut town.initial_wood, args[6])?;
        }
        _ => unreachable!("village command was filtered before parsing"),
    }
    Ok(())
}

fn split_arguments(arguments: &str, expected: usize) -> io::Result<Vec<&str>> {
    let arguments = arguments
        .strip_suffix(')')
        .ok_or_else(|| invalid("unterminated village record"))?;
    let mut quoted = false;
    let values: Vec<_> = arguments
        .split(|character| match character {
            '"' => {
                quoted = !quoted;
                false
            }
            ',' => !quoted,
            _ => false,
        })
        .map(str::trim)
        .collect();
    if quoted || values.len() != expected {
        return Err(invalid("invalid village record arguments"));
    }
    Ok(values)
}

fn quoted(value: &str) -> io::Result<&str> {
    value
        .strip_prefix('"')
        .and_then(|inner| inner.strip_suffix('"'))
        .ok_or_else(|| invalid("expected a quoted village value"))
}

fn map_position(value: &str, land: &Landscape) -> io::Result<Vec2> {
    let (x, z) = value
        .split_once(',')
        .ok_or_else(|| invalid("expected an X,Z village position"))?;
    let coordinate = |value: &str| value.trim().parse::<f32>().map_err(io::Error::other);
    let (x, z) = (coordinate(x)?, coordinate(z)?);
    if !x.is_finite() || !z.is_finite() || land.height_at(x, z).is_none() {
        return Err(invalid(format!(
            "village position {value} is outside the landscape"
        )));
    }
    Ok(Vec2::new(x, -z))
}

fn add_stock(total: &mut u32, value: &str) -> io::Result<()> {
    let amount = value.parse().map_err(io::Error::other)?;
    *total = total
        .checked_add(amount)
        .ok_or_else(|| invalid("village starting stock is out of range"))?;
    Ok(())
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

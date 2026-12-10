//! Reads the placement commands of a land script (`Scripts/LandN.txt`) and
//! turns those that scripts can see into script objects.

use bevy::math::{Vec2, Vec3};

use super::world::{ObjectType, Spawn};
use crate::legacy::Landscape;

/// One `COMMAND(arg, "quoted arg", ...)` line.
#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub name: String,
    pub args: Vec<String>,
}

pub fn parse_commands(source: &str) -> Vec<Command> {
    source
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let open = line.find('(')?;
            let close = line.rfind(')')?;
            let name = line[..open].trim();
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b == b'_' || b.is_ascii_digit())
            {
                return None;
            }
            let mut args = Vec::new();
            let mut current = String::new();
            let mut quoted = false;
            for ch in line[open + 1..close.max(open + 1)].chars() {
                match ch {
                    '"' => quoted = !quoted,
                    ',' if !quoted => args.push(std::mem::take(&mut current).trim().to_owned()),
                    _ => current.push(ch),
                }
            }
            if !current.trim().is_empty() || !args.is_empty() {
                args.push(current.trim().to_owned());
            }
            Some(Command {
                name: name.to_owned(),
                args,
            })
        })
        .collect()
}

pub fn parse_point(text: &str) -> Option<Vec2> {
    let (x, z) = text.split_once(',')?;
    Some(Vec2::new(x.trim().parse().ok()?, z.trim().parse().ok()?))
}

pub fn player_number(name: &str) -> i32 {
    match name.trim() {
        "PLAYER_ONE" => 1,
        "PLAYER_TWO" => 2,
        "PLAYER_THREE" => 3,
        "PLAYER_FOUR" => 4,
        "PLAYER_FIVE" => 5,
        "PLAYER_SIX" => 6,
        "PLAYER_SEVEN" => 7,
        _ => 0,
    }
}

/// Feature subtypes that scripts search for by number. The rest default to
/// the generic value `-1`, which only matches "any subtype" searches.
fn feature_subtype(name: &str) -> i32 {
    let key: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();
    match key.as_str() {
        "aztcolmechead" => 0,
        "aztcstatue" => 1,
        "aztcsuntemple" => 2,
        "aztctemple" => 3,
        "egptneedle" => 4,
        "egptpyramid" => 5,
        "egptwell" => 6,
        "grekacropolis" => 7,
        "tibtlargepiller" => 8,
        "tibttemple" => 9,
        "mineentrance" => 10,
        "prisonpillar1" => 11,
        "prisonpillar2" => 12,
        "prisonpillar3" => 13,
        "fpipercave" => 27,
        "fpipercaverock" => 28,
        "champi" => 45,
        "magicmushroom" => 54,
        "toadstool" => 67,
        "ark" => 68,
        "arkdrydock" => 69,
        "arkwreck" => 70,
        "whale" => 71,
        "phonebox" => 72,
        "pier" => 73,
        "crater" => 74,
        "tombstone" => 75,
        _ => -1,
    }
}

/// Builds the script-visible objects of a land.
pub fn spawns(commands: &[Command], land: &Landscape) -> Vec<Spawn> {
    let ground = |point: Vec2| {
        Vec3::new(
            point.x,
            land.height_at(point.x, point.y).unwrap_or(0.0),
            point.y,
        )
    };
    let mut towns: Vec<(i32, Vec2)> = Vec::new();
    let mut abodes: Vec<(Vec2, i32)> = Vec::new();
    let mut out = Vec::new();
    let number = |text: &String| text.trim().parse::<f32>().unwrap_or(0.0);
    for command in commands {
        let a = &command.args;
        let point = |index: usize| a.get(index).and_then(|text| parse_point(text));
        let spawn = |kind: ObjectType, subtype: i32, at: Vec2| Spawn {
            kind,
            subtype,
            position: ground(at),
            ..Spawn::default()
        };
        match command.name.as_str() {
            "CREATE_TOWN" => {
                if let Some(at) = point(1) {
                    let index = number(&a[0]) as i32;
                    towns.push((index, at));
                    out.push(Spawn {
                        player: a.get(2).map_or(0, |p| player_number(p)),
                        town_index: Some(index),
                        name: a.get(4).cloned().unwrap_or_default(),
                        ..spawn(ObjectType::Town, -1, at)
                    });
                }
            }
            "CREATE_ABODE" | "CREATE_TOWN_CENTRE" | "CREATE_PLANNED_ABODE" => {
                if let Some(at) = point(1) {
                    let town = number(&a[0]) as i32;
                    abodes.push((at, town));
                    let planned = command.name == "CREATE_PLANNED_ABODE";
                    out.push(Spawn {
                        town_index: Some(town),
                        name: a.get(2).cloned().unwrap_or_default(),
                        built: if planned { 0.0 } else { 1.0 },
                        ..spawn(ObjectType::Abode, -1, at)
                    });
                }
            }
            "CREATE_PLANNED_CITADEL" | "CREATE_CITADEL" => {
                if let Some(at) = point(1) {
                    out.push(Spawn {
                        player: a.get(3).map_or(0, |p| player_number(p)),
                        town_index: Some(number(&a[0]) as i32),
                        built: if command.name == "CREATE_CITADEL" {
                            1.0
                        } else {
                            0.0
                        },
                        ..spawn(ObjectType::Citadel, -1, at)
                    });
                }
            }
            "CREATE_WORSHIP_SITE" => {
                if let Some(at) = point(1) {
                    out.push(Spawn {
                        town_index: Some(number(&a[0]) as i32),
                        ..spawn(ObjectType::WorshipSite, -1, at)
                    });
                }
            }
            "CREATE_VILLAGER_POS" => {
                if let (Some(at), Some(home)) = (point(0), point(1)) {
                    let name = a.get(2).cloned().unwrap_or_default();
                    let town = abodes
                        .iter()
                        .min_by(|x, y| x.0.distance(home).total_cmp(&y.0.distance(home)))
                        .map(|abode| abode.1);
                    let child = name.contains("CHILD");
                    out.push(Spawn {
                        town_index: town,
                        name,
                        age: number(a.get(3).unwrap_or(&String::new())),
                        ..spawn(
                            if child {
                                ObjectType::VillagerChild
                            } else {
                                ObjectType::Villager
                            },
                            -1,
                            at,
                        )
                    });
                }
            }
            "CREATE_NEW_FEATURE" => {
                if let Some(at) = point(0) {
                    let name = a.get(1).cloned().unwrap_or_default();
                    out.push(Spawn {
                        name: name.clone(),
                        ..spawn(ObjectType::Feature, feature_subtype(&name), at)
                    });
                }
            }
            "CREATE_MOBILE_STATIC" => {
                if let Some(at) = point(0) {
                    let subtype = number(&a[1]) as i32;
                    let kind = if (16..=47).contains(&subtype) || subtype == 2 {
                        ObjectType::Rock
                    } else {
                        ObjectType::MobileStatic
                    };
                    let mut object = spawn(kind, subtype, at);
                    object.scale = a.get(6).map_or(1.0, number);
                    // Rocks are both rocks and mobile statics to scripts.
                    object.alias = Some(ObjectType::MobileStatic);
                    out.push(object);
                }
            }
            "CREATE_MOBILEOBJECT" => {
                if let Some(at) = point(0) {
                    out.push(spawn(ObjectType::MobileObject, number(&a[1]) as i32, at));
                }
            }
            "CREATE_NEW_ANIMAL" => {
                if let Some(at) = point(0) {
                    out.push(spawn(ObjectType::Animal, number(&a[1]) as i32, at));
                }
            }
            "CREATE_FLOCK" => {
                if let Some(at) = point(1) {
                    out.push(spawn(ObjectType::Flock, -1, at));
                }
            }
            "CREATE_ANIMATED_STATIC" => {
                if let Some(at) = point(0) {
                    // Scripts find these as features, such as the gate
                    // stone plinth.
                    out.push(Spawn {
                        name: a.get(1).cloned().unwrap_or_default(),
                        alias: Some(ObjectType::Feature),
                        ..spawn(ObjectType::AnimatedStatic, -1, at)
                    });
                }
            }
            "CREATE_NEW_TREE" => {
                if let Some(at) = point(1) {
                    out.push(spawn(ObjectType::Tree, number(&a[2]) as i32, at));
                }
            }
            "CREATE_DEAD_TREE" => {
                if let Some(at) = point(0) {
                    out.push(spawn(ObjectType::DeadTree, -1, at));
                }
            }
            "CREATE_NEW_TOWN_FIELD" => {
                if let Some(at) = point(1) {
                    out.push(Spawn {
                        town_index: Some(number(&a[0]) as i32),
                        ..spawn(ObjectType::Field, -1, at)
                    });
                }
            }
            "CREATE_TOWN_FISH_FARM" => {
                if let Some(at) = point(1) {
                    out.push(Spawn {
                        town_index: Some(number(&a[0]) as i32),
                        ..spawn(ObjectType::Field, 1, at)
                    });
                }
            }
            "CREATE_STREET_LANTERN" => {
                if let Some(at) = point(0) {
                    out.push(spawn(ObjectType::MobileStatic, 7, at));
                }
            }
            "CREATE_BONFIRE" => {
                if let Some(at) = point(0) {
                    out.push(spawn(ObjectType::MobileStatic, 8, at));
                }
            }
            "CREATE_POT" => {
                if let Some(at) = point(0) {
                    out.push(spawn(ObjectType::MobileObject, 10, at));
                }
            }
            _ => {}
        }
    }
    // Resolve town indices to the town positions so the world can link them.
    for spawn in &mut out {
        if spawn.kind != ObjectType::Town
            && let Some(index) = spawn.town_index
            && let Some((_, at)) = towns.iter().find(|town| town.0 == index)
        {
            spawn.town_position = Some(*at);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_quoted_arguments() {
        let commands = parse_commands(
            "VERSION(2.3)\r\nCREATE_TOWN(0, \"1865.61,2641.24\", \"PLAYER_ONE\", 7, \"NORSE\")\r\nREM nothing\r\n",
        );
        assert_eq!(commands.len(), 2);
        assert_eq!(
            commands[1].args,
            ["0", "1865.61,2641.24", "PLAYER_ONE", "7", "NORSE"]
        );
        assert_eq!(
            parse_point(&commands[1].args[1]),
            Some(Vec2::new(1865.61, 2641.24))
        );
    }
}

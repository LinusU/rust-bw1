//! Native functions about creatures.
//!
//! The player's creature is a script object that walks where scripts or the
//! player send it, carries objects and remembers what it was taught. It does
//! not model the original's learning mind; scripts that wait for behaviour
//! see it happen when they ask for it.

use bevy::math::Vec3;

use super::{
    host::CampaignHost,
    world::{Motion, ObjectType},
};
use crate::lhvm::{NativeContext, Value};

/// Property slot holding the object a creature carries.
pub const CARRIED: i32 = 2000;
/// Property slot holding the object a creature is leashed to.
pub const LEASHED_TO: i32 = 2001;
/// `LEASHED_TO` value for a creature the player leads by the hand.
pub const LEASHED_TO_HAND: f32 = -1.0;
/// Property slot holding the creature's development stage.
pub const DEV_STAGE: i32 = 2002;
/// The action a script last told the creature to do.
pub const ACTION: i32 = 2003;
/// The creature action that starts a fight with another creature.
pub const FIGHT: i32 = 21;
/// The creature action that pulls a buried thing up and holds it there.
pub const PULL_UP: i32 = 56;
/// The creature action that throws one object at another.
pub const THROW: i32 = 15;
/// The actions that only turn the creature towards their target, which may be
/// a marker far off: pointing at it, looking at the camera or the object, and
/// looking without coming closer.
const TURNS_ONLY: [i32; 5] = [82, 163, 168, 188, 189];

fn vec3(args: &[Value], at: usize) -> Vec3 {
    Vec3::new(args[at].float(), args[at + 1].float(), args[at + 2].float())
}

pub fn make_player_creature(host: &mut CampaignHost, id: u32) {
    if let Some(previous) = host.world.creature
        && previous != id
        && let Some(object) = host.world.get_mut(previous)
    {
        object.player = 0;
    }
    if let Some(object) = host.world.get_mut(id) {
        object.player = 1;
        host.world.creature = Some(id);
    }
}

pub fn call(
    host: &mut CampaignHost,
    _context: &mut NativeContext<'_>,
    name: &str,
    a: &[Value],
) -> Option<Vec<Value>> {
    let world = &mut host.world;
    Some(match name {
        "CALL_PLAYER_CREATURE" => {
            let player = a[0].int();
            let id = if player == 1 {
                world
                    .creature
                    .filter(|id| world.get(*id).is_some())
                    .unwrap_or(0)
            } else {
                // The player's latest creature: a newly loaded one replaces
                // the last.
                world
                    .objects
                    .values()
                    .filter(|o| o.alive && o.kind == ObjectType::Creature && o.player == player)
                    .map(|o| o.id)
                    .max()
                    .unwrap_or(0)
            };
            vec![Value::Object(id)]
        }
        "LOAD_MY_CREATURE" => {
            let at = vec3(a, 0);
            let id = match world.creature.filter(|id| world.get(*id).is_some()) {
                Some(id) => {
                    let at = world.ground(at);
                    if let Some(object) = world.get_mut(id) {
                        object.position = at;
                    }
                    id
                }
                None => world.create(ObjectType::Creature, 3, at),
            };
            make_player_creature(host, id);
            vec![]
        }
        "LOAD_CREATURE" => {
            // (subtype, name text, player, position)
            let at = vec3(a, 3);
            let id = world.create(ObjectType::Creature, a[0].int(), at);
            if let Some(object) = world.get_mut(id) {
                object.player = a[2].int();
            }
            vec![]
        }
        "SWAP_CREATURE" => {
            let new = a[1].object();
            make_player_creature(host, new);
            vec![]
        }
        "CREATURE_SET_PLAYER" => {
            make_player_creature(host, a[0].object());
            vec![]
        }
        "CREATURE_CREATE_RELATIVE_TO_CREATURE" => {
            // (creature, scale, position, subtype)
            let at = vec3(a, 2);
            let id = world.create(ObjectType::Creature, a[5].int(), at);
            if let Some(object) = world.get_mut(id) {
                object.scale = a[1].float().max(0.1);
            }
            vec![Value::Object(id)]
        }
        "CREATURE_DO_ACTION" => {
            let (creature, action, target, with) =
                (a[0].object(), a[1].int(), a[2].object(), a[3].object());
            if action == FIGHT && target != 0 {
                world.start_fight(creature, target);
            }
            if let Some(object) = world.get_mut(creature) {
                if action == PULL_UP && target != 0 {
                    object
                        .properties
                        .insert(super::world::PULLING, target as f32);
                } else {
                    object.properties.remove(&super::world::PULLING);
                }
            }
            if action == THROW && target != 0 && with != 0 {
                // Throw `target` at `with`.
                world.throw_at(target, world.position(creature) + Vec3::Y * 6.0, with);
            }
            let at = world.position(target);
            let turns = TURNS_ONLY.contains(&action);
            if turns
                && target != 0
                && let Some(object) = world.get_mut(creature)
            {
                let offset = at - object.position;
                object.angle = offset.x.atan2(offset.z);
                object.motion = None;
            }
            if action != THROW && !turns && target != 0 && target != creature {
                let speed = world.get(creature).map_or(14.0, |o| o.kind.speed());
                if let Some(object) = world.get_mut(creature) {
                    object.motion = Some(Motion {
                        target: at,
                        radius: 6.0,
                        speed,
                    });
                }
            }
            if with != 0
                && action != THROW
                && let Some(object) = world.get_mut(creature)
            {
                object.properties.insert(CARRIED, with as f32);
            }
            let previous = world
                .get_mut(creature)
                .and_then(|object| object.properties.insert(ACTION, action as f32));
            if previous != Some(action as f32) {
                world.say(format!("creature action {action}"));
            }
            vec![]
        }
        "IN_CREATURE_HAND" => {
            let (item, creature) = (a[0].object(), a[1].object());
            let carried = world
                .get(creature)
                .and_then(|o| o.properties.get(&CARRIED).copied())
                .is_some_and(|held| held as u32 == item && item != 0);
            vec![Value::Bool(carried)]
        }
        "GET_OBJECT_HELD" if a.len() == 1 => {
            let held = world
                .get(a[0].object())
                .and_then(|o| o.properties.get(&CARRIED).copied())
                .unwrap_or(0.0);
            vec![Value::Object(held as u32)]
        }
        "SET_CREATURE_HOME"
        | "SET_CREATURE_NAME"
        | "SET_CREATURE_CREED_PROPERTIES"
        | "CREATURE_AUTOSCALE"
        | "SET_CREATURE_ONLY_DESIRE"
        | "SET_CREATURE_ONLY_DESIRE_OFF"
        | "CREATURE_SET_DESIRE_VALUE"
        | "CREATURE_SET_DESIRE_ACTIVATED"
        | "CREATURE_SET_DESIRE_MAXIMUM"
        | "CREATURE_SET_AGENDA_PRIORITY"
        | "CREATURE_SET_KNOWS_ACTION"
        | "CREATURE_LEARN_EVERYTHING"
        | "CREATURE_LEARN_EVERYTHING_EXCLUDING"
        | "SET_CREATURE_AUTO_FIGHTING"
        | "CREATURE_FORCE_FRIENDS"
        | "CREATURE_IN_DEV_SCRIPT"
        | "SET_CREATURE_IN_TEMPLE"
        | "CREATURE_REACTION"
        | "CREATURE_SPELL_REVERSION"
        | "SET_CREATURE_HELP"
        | "SET_CREATURE_FOLLOW_MASTER"
        | "SET_CREATURE_DISTANCE_FOLLOW"
        | "CREATURE_CLEAR_FIGHT_QUEUE"
        | "SET_CREATURE_CAN_DROP"
        | "CREATURE_TURN_OFF_ALL_DESIRES"
        | "SET_ATTACK_OWN_TOWN"
        | "SET_CREATURE_MASTER"
        | "CREATURE_FORCE_FINISH"
        | "CREATURE_INTERACTING_WITH"
        | "CREATURE_HELP_ON"
        | "SET_CREATURE_ARENA" => {
            if name == "SET_CREATURE_HOME" {
                let at = vec3(a, 1);
                world.say(format!("creature home at {:.0},{:.0}", at.x, at.z));
            }
            vec![]
        }
        "SET_CREATURE_DEV_STAGE" => {
            if let Some(object) = world.get_mut(a[0].object()) {
                object.properties.insert(DEV_STAGE, a[1].float());
            }
            vec![]
        }
        // (creature type): whether the player unlocked this bonus
        // creature online. Only the creature breeder asks, and on an install
        // that unlocked none it offers no creatures.
        "IS_CREATURE_AVAILABLE" => vec![Value::Bool(false)],
        "IS_FIGHTING" => vec![Value::Bool(world.is_fighting(a[0].object()))],
        "GET_CREATURE_FIGHT_ACTION" => {
            vec![Value::Float(world.fight_action(a[0].object()) as f32)]
        }
        "CREATURE_FIGHT_QUEUE_HITS" => {
            let hits = world.fight_hits.get(&a[0].object()).copied().unwrap_or(0);
            vec![Value::Float(hits as f32)]
        }
        "SET_CREATURE_QUEUE_FIGHT_MOVE" => {
            world.queue_fight_move(a[0].object(), a[1].int());
            vec![]
        }
        "GET_DESIRE" => vec![Value::Float(0.0)],
        "GET_INTERACTION_MAGNITUDE" => {
            let magnitude = world
                .get(a[0].object())
                .and_then(|o| o.properties.get(&super::world::INTERACTION).copied())
                .unwrap_or(0.0);
            vec![Value::Float(magnitude)]
        }
        "GET_TARGET_OBJECT" => vec![Value::Object(0)],
        "IS_LEASHED" => {
            let leashed = world
                .get(a[0].object())
                .is_some_and(|o| o.properties.get(&LEASHED_TO).is_some_and(|v| *v != 0.0));
            vec![Value::Bool(leashed)]
        }
        "IS_LEASHED_TO_OBJECT" => {
            let target = a[1].object() as f32;
            let leashed = world
                .get(a[0].object())
                .is_some_and(|o| o.properties.get(&LEASHED_TO) == Some(&target));
            vec![Value::Bool(leashed)]
        }
        "GET_OBJECT_LEASH_TYPE" => vec![Value::Float(2.0)],
        "DETACH_OBJECT_LEASH" => {
            if let Some(object) = world.get_mut(a[0].object()) {
                object.properties.remove(&LEASHED_TO);
            }
            vec![]
        }
        "ATTACH_OBJECT_LEASH_TO_OBJECT" => {
            let target = a[1].object() as f32;
            if let Some(object) = world.get_mut(a[0].object()) {
                object.properties.insert(LEASHED_TO, target);
            }
            vec![]
        }
        "ATTACH_OBJECT_LEASH_TO_HAND" => {
            if let Some(object) = world.get_mut(a[0].object()) {
                object.properties.insert(LEASHED_TO, LEASHED_TO_HAND);
            }
            vec![]
        }
        // (player): the player lets go of the leash, as scripts do once
        // the creature has caught what it was leashed to.
        "TOGGLE_LEASH" => {
            if let Some(creature) = world.creature
                && let Some(object) = world.get_mut(creature)
            {
                object.properties.remove(&LEASHED_TO);
            }
            vec![]
        }
        "SET_LEASH_WORKS" => vec![],
        _ => return None,
    })
}

//! A stand-in player for headless runs.
//!
//! It looks at what waiting scripts asked the game during the last tick and
//! does what a player would: reads dialogue, flies the camera to the place a
//! script measures the camera against, clicks objects scripts wait to be
//! clicked and picks up objects scripts wait to see in the hand. It only uses
//! the actions available to a real player through the front-end.

use bevy::math::Vec3;

use super::{
    host::{CampaignHost, property},
    world::{ObjectType, PLAYER, event},
};
use crate::lhvm::{NATIVES, vm::TaskId};

/// How close the creature must come for a goal to count as reached.
/// Clicks on one object after which a side quest only gets every other
/// `TIRED_SPELL` seconds.
const TIRED_CLICKS: u32 = 30;
const TIRED_SPELL: f64 = 30.0;
/// How soon after a click a line of dialogue counts as its answer.
const ANSWERED: f64 = 10.0;
/// How long a scroll that only said what it said before is left alone, in
/// seconds.
const REPEATED_MEMORY: f64 = 600.0;
const REACHED: f32 = 40.0;
/// How long a reached goal yields to others, in seconds.
const REACHED_MEMORY: f64 = 300.0;

/// How close the camera must come for a place to count as visited.
const VISITED: f32 = 60.0;
/// How long a visited place yields to others, in seconds.
const VISITED_MEMORY: f64 = 120.0;

/// How long the hand keeps heading for one place a script measures it
/// against, in seconds.
const HOVER_STICK: f64 = 4.0;

/// A pause this long between sounds starts a new sequence.
const RING_GAP: f64 = 3.0;
/// How long the player keeps trying to win over a town a script looked at.
const WATCH_MEMORY: f64 = 60.0;

#[derive(Default)]
pub struct Autoplayer {
    /// Seconds a line stays up before the player dismisses it.
    pub reading_delay: f64,
    pub actions: Vec<String>,
    /// When the player last clicked each object and how often, to take
    /// turns between the objects scripts wait on.
    clicks: std::collections::HashMap<u32, (f64, u32)>,
    /// The scroll last clicked, when, and the last line heard since, while
    /// lines may still be its answer.
    asked: Option<(u32, f64, Option<i32>)>,
    /// The lines heard after clicking each scroll.
    answers: std::collections::HashSet<(u32, i32)>,
    /// Scrolls that only repeated themselves, and when.
    repeated: std::collections::HashMap<u32, f64>,
    /// Objects the player put down and when, so it does not pick them
    /// straight back up.
    put_down: Vec<(u32, f64)>,
    last_throw: f64,
    /// Objects scripts last sounded out in turn, how many of them the
    /// player has clicked since, and when the last one sounded.
    sequence: Vec<u32>,
    replayed: usize,
    last_ring: f64,
    last_replay: f64,
    /// Towns scripts watched, and when.
    watched: std::collections::HashMap<u32, f64>,
    /// Where scripts measured the leashed creature against last tick.
    goals: Vec<Vec3>,
    /// Where the hand is heading, and since when.
    hover: Option<(Vec3, f64)>,
    /// Places the camera has flown to, and when it got there.
    visited: Vec<(Vec3, f64)>,
    /// Goals the creature has been led to, and when it got there.
    reached: Vec<(Vec3, f64)>,
    /// When the creature last landed a blow.
    last_punch: f64,
    /// Throws made to win over each town.
    impressed: std::collections::BTreeMap<u32, u32>,
    /// The store a script last checked the contents of.
    checked_store: Option<u32>,
    /// Fight moves made, to alternate dodges and strikes.
    punches: u32,
    /// When the player last put the leash on or took it off.
    last_leash: f64,
    /// Where the player has taken each object before.
    tried: std::collections::HashMap<u32, Vec<Vec3>>,
}

/// What the player decided to do this tick.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    ReadLine,
    FlyTo(Vec3),
    Click(u32),
    PickUp(u32),
    Drop(Vec3),
    Throw(Vec3),
    Rotate(f32),
    Pitch(f32),
    Zoom(f32),
    DoubleClick(Vec3),
    EnterTemple,
    LeaveTemple,
    /// Throw something into a town to impress it.
    Impress(u32),
    /// Move the empty hand over a place.
    Hover(Vec3),
    /// Stroke the creature the hand is locked onto.
    Stroke,
    /// Have the creature land a blow in its fight.
    Punch,
    /// Have the creature block the blows coming at it.
    Block,
    /// Have the creature step aside in its fight.
    Dodge,
    /// Hold down keys, by scan code, until the next tick.
    Keys(Vec<i32>),
    /// Pull up what the hand is locked onto.
    Pull,
    /// Put the leash on the creature, or take it off.
    Leash,
    /// Tie the leash to an object.
    TieLeash(u32),
    /// Take the creature by the leash, untying it from anything else.
    LeashToHand,
}

impl Autoplayer {
    pub fn new() -> Self {
        Self {
            reading_delay: 0.3,
            ..Self::default()
        }
    }

    /// Chooses actions from the calls waiting scripts made last tick.
    /// Decides what to do about what the `focus` tasks wait for. Clicks the
    /// `primary` tasks, the storyline's own chain, want come first.
    pub fn decide(
        &mut self,
        host: &CampaignHost,
        focus: &[TaskId],
        primary: &[TaskId],
    ) -> Vec<Action> {
        let world = &host.world;
        let now = world.time;
        let mut actions = Vec::new();
        if let Some(line) = &world.dialogue.line
            && !line.read
            && now - line.started >= self.reading_delay
        {
            actions.push(Action::ReadLine);
        }
        // A scroll that answers as it did before, such as advice on what to
        // do next, has nothing new to tell for a while.
        // Others may speak first, so every line heard soon after counts.
        if let Some((scroll, at, heard)) = self.asked {
            let line = world.dialogue.line.as_ref();
            if let Some(line) = line.filter(|line| line.started >= at && Some(line.text) != heard) {
                if !self.answers.insert((scroll, line.text)) {
                    self.repeated.insert(scroll, now);
                }
                self.asked = Some((scroll, at, Some(line.text)));
            }
            if now - at > ANSWERED {
                self.asked = None;
            }
        }
        let camera_free = world.camera.owner.is_none();
        let camera = world.camera.position;
        let held = world.hand.held.map(|id| world.position(id));
        // Places a script measures the held object against.
        let mut carry: Vec<Vec3> = Vec::new();
        let hand = world.hand.position;
        let mut hover: Option<Vec3> = None;
        // Places scripts measure the leashed creature against.
        let mut goals: Vec<(Vec3, Vec3)> = Vec::new();
        let leashed_creature = world.creature.filter(|id| {
            world.get(*id).is_some_and(|o| {
                o.properties.get(&super::creature::LEASHED_TO)
                    == Some(&super::creature::LEASHED_TO_HAND)
            })
        });
        // Places scripts measure the camera against, newest task first.
        let mut flights: Vec<Vec3> = Vec::new();
        let mut double_click = false;
        let mut pick_ups: Vec<u32> = Vec::new();
        let mut receptacle: Option<Vec3> = None;
        let mut click_candidates: Vec<u32> = Vec::new();
        let mut stroke = false;
        let mut punch = false;
        let mut block = false;
        let mut dodge = false;
        let mut keys: Vec<i32> = Vec::new();
        let mut pull: Option<u32> = None;
        let mut pullables: Vec<u32> = Vec::new();
        let mut watched_locks: Vec<u32> = Vec::new();
        let mut rung: Vec<u32> = Vec::new();
        let mut hold_lock = false;
        // What the hand, holding the leash, tells the creature to fetch.
        let mut leash_click: Option<u32> = None;
        // Act on what the storyline's tasks wait for, the most recently
        // started first.
        // Things a task does nothing but wait for the creature to hold;
        // others only check it as part of something else.
        let wanted_in_creature_hand: Vec<u32> = focus
            .iter()
            .filter_map(|task| host.polls.get(task))
            .filter_map(|polls| match polls.as_slice() {
                [(index, args)] if NATIVES[*index].name == "IN_CREATURE_HAND" => {
                    Some(args[0].object())
                }
                _ => None,
            })
            .collect();
        let calls = focus
            .iter()
            .rev()
            .filter_map(|task| Some((primary.contains(task), host.polls.get(task)?)))
            .flat_map(|(primary, polls)| polls.iter().map(move |call| (primary, call)));
        let mut primary_clicks: Vec<u32> = Vec::new();
        // Whether the storyline's chain itself wants the creature led, or
        // the held object taken somewhere.
        let mut primary_goal = false;
        let mut primary_carry = false;
        // Everything the focus tasks asked about this tick.
        let watched_objects: Vec<u32> = focus
            .iter()
            .filter_map(|task| host.polls.get(task))
            .flatten()
            .flat_map(|(_, args)| args.iter())
            .filter_map(|value| match value {
                crate::lhvm::Value::Object(id) => Some(*id),
                _ => None,
            })
            .collect();
        {
            let mut last_position: Option<u32> = None;
            for (from_primary, (index, args)) in calls {
                let clicks_before = click_candidates.len();
                let name = NATIVES[*index].name;
                // A script sounding something out, as in a sequence to repeat.
                if name == "PLAY_SOUND_EFFECT"
                    && let Some(id) = last_position
                    && self.clicks.get(&id).is_none_or(|(at, _)| now - at > 1.0)
                {
                    rung.push(id);
                }
                last_position = (name == "GET_POSITION").then(|| args[0].object());
                match name {
                    "GET_DISTANCE" => {
                        let a = Vec3::new(args[0].float(), args[1].float(), args[2].float());
                        let b = Vec3::new(args[3].float(), args[4].float(), args[5].float());
                        let other = if !camera_free {
                            None
                        } else if a.distance(camera) < 0.01 {
                            Some(b)
                        } else if b.distance(camera) < 0.01 {
                            Some(a)
                        } else {
                            None
                        };
                        if let Some(target) = other
                            && target != Vec3::ZERO
                            && !flights.contains(&target)
                        {
                            flights.push(target);
                        }
                        // Places a script measures the creature against, other
                        // than the hand and what it holds.
                        if let Some(creature) = world.creature {
                            let at = world.position(creature);
                            let goal = if a.distance(at) < 0.01 {
                                Some(b)
                            } else if b.distance(at) < 0.01 {
                                Some(a)
                            } else {
                                None
                            };
                            let in_hand = |p: Vec3| {
                                p.distance(hand) < 0.01
                                    || world
                                        .hand
                                        .held
                                        .is_some_and(|id| world.position(id).distance(p) < 0.01)
                            };
                            if let Some(goal) = goal.filter(|goal| {
                                *goal != Vec3::ZERO && goal.distance(at) > 8.0 && !in_hand(*goal)
                            }) && at != Vec3::ZERO
                            {
                                goals.push((at, goal));
                                primary_goal |= from_primary;
                            }
                        }
                        // Move the hand over what a script measures it against.
                        let camera = world.camera.position;
                        if world.hand.held.is_none()
                            && hover.is_none()
                            && a.distance(camera) > 0.01
                            && b.distance(camera) > 0.01
                        {
                            if a.distance(hand) < 0.01 && b != Vec3::ZERO && b.distance(hand) > 2.0
                            {
                                hover = Some(b);
                            } else if b.distance(hand) < 0.01
                                && a != Vec3::ZERO
                                && a.distance(hand) > 2.0
                            {
                                hover = Some(a);
                            }
                        }
                        // Carry what the hand holds to where a script wants it.
                        if let Some(held) = held {
                            if a.distance(held) < 0.01 && b != Vec3::ZERO {
                                carry.push(b);
                                primary_carry |= from_primary;
                            } else if b.distance(held) < 0.01 && a != Vec3::ZERO {
                                carry.push(a);
                                primary_carry |= from_primary;
                            }
                        }
                    }
                    "GET_TOTAL_EVENTS" if camera_free => match args[0].int() {
                        event::ROTATE => actions.push(Action::Rotate(6.0)),
                        event::PITCH => actions.push(Action::Pitch(3.0)),
                        event::ZOOM => actions.push(Action::Zoom(2.0)),
                        event::DOUBLE_CLICK_LAND | event::DOUBLE_CLICK_OBJECT => {
                            double_click = true
                        }
                        _ => {}
                    },
                    "IS_LOCKED_INTERACTION" => {
                        watched_locks.push(args[0].object());
                        if world.is_pullable(args[0].object()) {
                            // Pulling things up has its own order.
                        } else if world.hand.locked == Some(args[0].object()) {
                            // Hold on: clicking anything else lets go.
                            hold_lock = true;
                        } else {
                            click_candidates.push(args[0].object());
                        }
                    }
                    "GET_INTERACTION_MAGNITUDE" if world.hand.locked == Some(args[0].object()) => {
                        stroke = true;
                    }
                    // A script waiting for the hand to hold something: when
                    // the creature is about, bring it food.
                    // The storyline wants a miracle in hand: put down
                    // whatever else the hand carries.
                    "GET_OBJECT_HELD"
                        if args.is_empty()
                            && from_primary
                            && world.hand.held.is_some_and(|held| {
                                world
                                    .get(held)
                                    .is_some_and(|o| o.kind != ObjectType::OneShotSpell)
                            })
                            && watched_objects.iter().any(|id| {
                                world.get(*id).is_some_and(|o| {
                                    o.pickupable && o.kind == ObjectType::OneShotSpell
                                })
                            }) =>
                    {
                        actions.push(Action::Drop(world.hand.position));
                    }
                    "GET_OBJECT_HELD" if args.is_empty() && world.hand.held.is_none() => {
                        // A miracle a script watches comes first.
                        let miracle = watched_objects.iter().copied().find(|id| {
                            world
                                .get(*id)
                                .is_some_and(|o| o.pickupable && o.kind == ObjectType::OneShotSpell)
                        });
                        if let Some(miracle) = miracle {
                            pick_ups.push(miracle);
                        } else if let Some(creature) = world.creature
                            && let Some(food) = world
                                .objects
                                .values()
                                // Livestock, not people.
                                .filter(|o| o.alive && o.pickupable && o.kind == ObjectType::Animal)
                                .map(|o| (o.position.distance(world.position(creature)), o.id))
                                .filter(|(distance, _)| *distance < 400.0)
                                .min_by(|a, b| a.0.total_cmp(&b.0))
                        {
                            pick_ups.push(food.1);
                        }
                    }
                    // A script counting what the creature eats: bring it
                    // the food the hand holds.
                    "GET_ACTION_COUNT"
                        if args[0].int() == super::world::action::EAT
                            && Some(args[1].object()) == world.creature
                            && world
                                .hand
                                .held
                                .and_then(|id| world.get(id))
                                .is_some_and(|o| o.kind.is_edible()) =>
                    {
                        carry.push(world.position(args[1].object()));
                    }
                    // A script checking what a store holds: cast the
                    // miracle in hand on it.
                    "GET_RESOURCE"
                        if world
                            .hand
                            .held
                            .and_then(|id| world.get(id))
                            .is_some_and(|o| o.kind == ObjectType::OneShotSpell) =>
                    {
                        carry.push(world.position(args[1].object()));
                    }
                    "IS_LEASHED" if from_primary && Some(args[0].object()) == world.creature => {
                        let leashed = world.get(args[0].object()).is_some_and(|o| {
                            o.properties.contains_key(&super::creature::LEASHED_TO)
                        });
                        if !leashed && now - self.last_leash > 5.0 {
                            actions.push(Action::Leash);
                        }
                    }
                    // A script waiting for the leashed creature to hold
                    // something: click what the hand is over.
                    "GET_OBJECT_HELD"
                        if args.len() == 1 && Some(args[0].object()) == leashed_creature =>
                    {
                        if let Some(item) = world
                            .objects
                            .values()
                            .filter(|o| o.alive && o.pickupable && Some(o.id) != world.creature)
                            .map(|o| (o.position.distance(hand), o.id))
                            .filter(|(distance, _)| *distance < 10.0)
                            .min_by(|a, b| a.0.total_cmp(&b.0))
                        {
                            leash_click = Some(item.1);
                        }
                    }
                    // A script waiting for the creature to hold something:
                    // lead it there, then have it fetch the thing.
                    "IN_CREATURE_HAND"
                        if Some(args[1].object()) == world.creature
                            && wanted_in_creature_hand.contains(&args[0].object())
                            && world.get(args[0].object()).is_some_and(|o| o.pickupable)
                            && world.hand.held != Some(args[0].object()) =>
                    {
                        let (item, creature) = (args[0].object(), args[1].object());
                        let at = world.position(creature);
                        let item_at = world.position(item);
                        if leashed_creature.is_none() {
                            if now - self.last_leash > 20.0 && world.hand.held.is_none() {
                                actions.push(Action::LeashToHand);
                            }
                        } else if item_at.distance(at) > 20.0 {
                            goals.push((at, item_at));
                        } else if item_at.distance(hand) < 10.0 {
                            leash_click = Some(item);
                        } else {
                            hover = hover.or(Some(item_at));
                        }
                    }
                    // Tie the leash to what a script wants the creature
                    // tied to, once the hand is over it.
                    "IS_LEASHED_TO_OBJECT"
                        if from_primary && Some(args[0].object()) == leashed_creature =>
                    {
                        let to = args[1].object();
                        if world.position(to).distance(hand) < 10.0 {
                            actions.push(Action::TieLeash(to));
                        } else {
                            hover = hover.or(Some(world.position(to)));
                        }
                    }
                    // Press a key a script waits for.
                    "KEY_DOWN" => keys.push(args[0].int()),
                    // Help the creature win a fight a script is watching.
                    "IS_FIGHTING" | "GET_CREATURE_FIGHT_ACTION" | "CREATURE_FIGHT_QUEUE_HITS"
                        if world.creature.is_some_and(|id| world.is_fighting(id))
                            && now - self.last_punch > 0.4 =>
                    {
                        // Block what comes in. A script watching the
                        // creature's own moves gets dodges and strikes in
                        // turn; otherwise strike.
                        let incoming = world
                            .creature
                            .and_then(|id| world.opponent(id))
                            .map(|id| world.fight_action(id))
                            .is_some_and(|action| action == super::world::fight::STRIKE);
                        let own = name == "GET_CREATURE_FIGHT_ACTION"
                            && Some(args[0].object()) == world.creature;
                        if incoming {
                            block = true;
                        } else if own && self.punches % 2 == 0 {
                            dodge = true;
                        } else {
                            punch = true;
                        }
                    }
                    // A puzzle object that reports what rests on it.
                    "OBJECT_INFO_BITS" if held.is_some() => {
                        let at = world.position(args[0].object());
                        if at != Vec3::ZERO {
                            receptacle = receptacle.or(Some(at));
                        }
                    }
                    "INSIDE_TEMPLE" if world.inside_temple.is_none() => {
                        actions.push(Action::EnterTemple);
                    }
                    "GAME_THING_CLICKED" => {
                        let id = args[0].object();
                        if id != 0 && world.get(id).is_some() {
                            click_candidates.push(id);
                        }
                    }
                    // A script waiting for something to be pulled up.
                    "GET_PROPERTY"
                        if args[0].int() == property::MAX_HEIGHT
                            && world.is_pullable(args[1].object()) =>
                    {
                        let id = args[1].object();
                        if !pullables.contains(&id) {
                            pullables.push(id);
                        }
                    }
                    "GET_PROPERTY" if args[0].int() == property::IN_HAND => {
                        let id = args[1].object();
                        if world.hand.held.is_none()
                            && world
                                .get(id)
                                .is_some_and(|o| o.pickupable && o.kind != ObjectType::Creature)
                        {
                            pick_ups.push(id);
                        }
                    }
                    _ => {}
                }
                if from_primary {
                    primary_clicks.extend_from_slice(&click_candidates[clicks_before..]);
                }
            }
        }
        // Fly to where a script wants the camera. Once there, other places
        // take their turn, so one script cannot hold the camera forever.
        self.visited.retain(|(_, at)| now - at < VISITED_MEMORY);
        for target in &flights {
            if camera.distance(*target) < VISITED
                && !self.visited.iter().any(|(v, _)| v.distance(*target) < 0.01)
            {
                self.visited.push((*target, now));
            }
        }
        let unvisited = |target: &&Vec3| {
            !self
                .visited
                .iter()
                .any(|(v, _)| v.distance(**target) < 0.01)
        };
        let fresh_flight = flights.iter().find(unvisited).copied();
        let fly: Option<Vec3> = fresh_flight.or(flights.first().copied());
        // A creature still holding something up that no script watches any
        // more is told to let go.
        if let Some(creature) = world.creature
            && let Some(target) = world
                .get(creature)
                .and_then(|o| o.properties.get(&super::world::PULLING))
            && !pullables.contains(&(*target as u32))
            && !watched_locks.contains(&(*target as u32))
        {
            click_candidates.push(creature);
        }
        // Things to pull up: raise the one by the creature first so it
        // sees how, let it sink back for the creature to take over, then
        // hold up another.
        let mut pull_click: Option<u32> = None;
        if !pullables.is_empty() {
            let creature_at = world.creature.map(|id| world.position(id));
            let by_creature =
                |id: u32| creature_at.is_some_and(|at| at.distance(world.position(id)) < 50.0);
            let height = |id: u32| host.property(property::HEIGHT, id);
            let top = |id: u32| host.property(property::MAX_HEIGHT, id);
            let creature_holds =
                |id: u32| world.is_held_interaction(id) && world.hand.locked != Some(id);
            let open: Vec<u32> = pullables
                .iter()
                .copied()
                .filter(|id| !creature_holds(*id))
                .collect();
            let holding = world.hand.locked.filter(|id| pullables.contains(id));
            // Clicking anything else would let go.
            hold_lock |= holding.is_some();
            match holding {
                Some(id) if height(id) < top(id) => pull = Some(id),
                // Up by the creature: let go once another needs the hand.
                Some(id) if by_creature(id) => {
                    pull_click = open
                        .iter()
                        .copied()
                        .find(|other| *other != id && !by_creature(*other));
                }
                Some(_) => {}
                None => {
                    pull_click = open
                        .iter()
                        .copied()
                        .filter(|id| height(*id) < top(*id))
                        .max_by_key(|id| by_creature(*id));
                }
            }
        }
        // Look around the temple a while, then go back out to the land.
        if world.inside_temple.is_some_and(|since| now - since > 8.0) {
            actions.push(Action::LeaveTemple);
        }
        // One click a tick. Click each thing twice, as some choices ask for
        // confirmation, before moving on to the next.
        // The storyline's own chain first: side puzzles must not click
        // between the two clicks of a confirmation.
        let from_chain = !primary_clicks.is_empty();
        let click = click_candidates
            .iter()
            .copied()
            .filter(|id| !from_chain || primary_clicks.contains(id))
            .filter(|id| self.clicks.get(id).is_none_or(|(at, _)| now - at > 1.5))
            .filter(|id| {
                self.repeated
                    .get(id)
                    .is_none_or(|at| now - at > REPEATED_MEMORY)
            })
            // A side quest that clicking has not moved on by now may want
            // something else: leave the hand free every other while, for
            // what the autoplayer does when idle.
            .filter(|id| {
                from_chain
                    || self
                        .clicks
                        .get(id)
                        .is_none_or(|(_, count)| *count < TIRED_CLICKS)
                    || (now / TIRED_SPELL) as i64 % 2 == 0
            })
            .min_by_key(
                |id| match self.clicks.get(id).map_or(0, |(_, count)| *count) {
                    1 => 0,
                    count => count + 1,
                },
            );
        // Repeat the last sequence of objects scripts sounded out.
        for id in rung {
            if now - self.last_ring > RING_GAP {
                self.sequence.clear();
                self.replayed = 0;
            }
            self.sequence.push(id);
            self.last_ring = now;
        }
        let replay = self
            .sequence
            .get(self.replayed)
            .copied()
            .filter(|id| click_candidates.contains(id) && now - self.last_ring > 0.5)
            .filter(|_| now - self.last_replay > 0.6);
        if replay.is_some() {
            self.replayed += 1;
            self.last_replay = now;
        }
        // Clicking a sounded-out object out of turn would break the sequence.
        let pending = self.replayed < self.sequence.len();
        let click = click.filter(|id| !(pending && self.sequence.contains(id)));
        let wants_fetch = leash_click.is_some();
        let leash_click =
            leash_click.filter(|id| self.clicks.get(id).is_none_or(|(at, _)| now - at > 1.5));
        if let Some(id) = replay
            .or(leash_click)
            .or(pull_click.filter(|id| self.clicks.get(id).is_none_or(|(at, _)| now - at > 1.5)))
            .or(click.filter(|_| !hold_lock))
        {
            actions.push(Action::Click(id));
        }
        if stroke {
            actions.push(Action::Stroke);
        }
        if block {
            actions.push(Action::Block);
        } else if dodge {
            actions.push(Action::Dodge);
        } else if punch {
            actions.push(Action::Punch);
        }
        if !keys.is_empty() {
            actions.push(Action::Keys(keys));
        }
        if pull.is_some() {
            actions.push(Action::Pull);
        }
        // When a script waits for the leashed creature to fetch something,
        // the hand must not take it instead.
        if wants_fetch {
            pick_ups.clear();
        }
        // Pick up one thing, preferring what has been tried least: a script
        // may watch several objects when only one of them is wanted.
        let tries = |id: u32| self.put_down.iter().filter(|(put, _)| *put == id).count();
        let last_put = |id: u32| {
            self.put_down
                .iter()
                .filter(|(put, _)| *put == id)
                .map(|(_, at)| *at)
                .fold(f64::NEG_INFINITY, f64::max)
        };
        if let Some(id) = pick_ups
            .iter()
            .copied()
            .filter(|id| now - last_put(*id) > 60.0)
            .min_by_key(|id| tries(*id))
        {
            actions.push(Action::PickUp(id));
        }
        // A food miracle in hand with nowhere else to go feeds the store a
        // script last checked, or else the nearest village store.
        if carry.is_empty()
            && let Some(spell) = world.hand.held.and_then(|id| world.get(id))
            && spell.kind == ObjectType::OneShotSpell
            && spell.subtype == super::world::miracle::FOOD
            && let Some(store) = self
                .checked_store
                .and_then(|id| world.get(id))
                .filter(|o| o.alive && o.is_store())
                .or_else(|| {
                    world
                        .objects
                        .values()
                        .filter(|o| o.alive && o.is_store())
                        .min_by(|a, b| {
                            a.position
                                .distance(hand)
                                .total_cmp(&b.position.distance(hand))
                        })
                })
        {
            carry.push(store.position);
        }
        // Take the held object somewhere it has not been taken yet.
        let mut targets: Vec<Vec3> = receptacle
            .into_iter()
            .chain(carry.iter().copied())
            .collect();
        targets.dedup_by(|a, b| a.distance(*b) < 1.0);
        let tried = world
            .hand
            .held
            .and_then(|id| self.tried.get(&id))
            .cloned()
            .unwrap_or_default();
        let untried = targets
            .iter()
            .copied()
            .find(|target| !tried.iter().any(|at| at.distance(*target) < 1.0));
        if let Some(target) = untried.or(targets.first().copied()) {
            actions.push(Action::Drop(target));
        }
        // Remember the towns scripts check the owner or the player's
        // belief of: some only look every few seconds.
        for (index, args) in host.polls.values().flatten() {
            if NATIVES[*index].name == "GET_RESOURCE" {
                self.checked_store = Some(args[1].object());
            }
            let town = match NATIVES[*index].name {
                "GET_PROPERTY" if args[0].int() == property::PLAYER => args[1].object(),
                "BELIEF_FOR_PLAYER" if args[1].int() == PLAYER as i32 => args[0].object(),
                _ => continue,
            };
            self.watched.insert(town, now);
        }
        // Places already looked at again and again need not keep the
        // hand from winning towns over.
        if actions.is_empty()
            && fresh_flight.is_none()
            && targets.is_empty()
            && now - self.last_throw > 1.5
        {
            // With nothing else to do, win over towns the scripts watch the
            // owner or the player's belief of.
            let watched = self
                .watched
                .iter()
                .filter(|(_, seen)| now - **seen < WATCH_MEMORY)
                .map(|(town, _)| *town)
                .filter(|id| {
                    world.get(*id).is_some_and(|town| {
                        town.kind == ObjectType::Town && town.alive && town.player != PLAYER as i32
                    })
                })
                // Take turns: a script may keep one town from changing
                // sides until something else is done.
                .min_by(|a, b| {
                    let throws = |id: &u32| self.impressed.get(id).copied().unwrap_or(0);
                    let distance = |id: &u32| world.position(*id).distance(world.camera.focus);
                    throws(a)
                        .cmp(&throws(b))
                        .then(distance(a).total_cmp(&distance(b)))
                });
            if let Some(town) = watched {
                actions.push(Action::Impress(town));
            }
        }
        // Lead the creature to a place that stays put, a short pull ahead,
        // taking it on the leash first.
        // A goal the creature has just reached yields to the others, so a
        // script that keeps measuring it cannot hold the creature there.
        self.reached.retain(|(_, at)| now - at < REACHED_MEMORY);
        for (at, goal) in &goals {
            if at.distance(*goal) < REACHED
                && !self.reached.iter().any(|(r, _)| r.distance(*goal) < 0.01)
            {
                self.reached.push((*goal, now));
            }
        }
        let stable: Vec<(Vec3, Vec3)> = goals
            .iter()
            .filter(|(_, goal)| self.goals.iter().any(|last| last.distance(*goal) < 0.01))
            .copied()
            .collect();
        let fresh = |goal: &Vec3| !self.reached.iter().any(|(r, _)| r.distance(*goal) < 0.01);
        let goal = stable
            .iter()
            .find(|(_, goal)| fresh(goal))
            .or(stable.first())
            .copied();
        self.goals = goals.iter().map(|(_, goal)| *goal).collect();
        // The storyline needs the creature led: put down whatever else the
        // hand carries, so it can take the leash.
        if primary_goal && !primary_carry && leashed_creature.is_none() && world.hand.held.is_some()
        {
            actions.retain(|action| !matches!(action, Action::Drop(_)));
            actions.push(Action::Drop(world.hand.position));
        }
        if goal.is_some()
            && leashed_creature.is_none()
            && now - self.last_leash > 20.0
            && world.hand.held.is_none()
        {
            actions.push(Action::LeashToHand);
        }
        let lead = goal
            .filter(|_| leashed_creature.is_some())
            .map(|(at, goal)| at + (goal - at).clamp_length_max(30.0));
        // Keep heading for the same place for a while, so scripts measuring
        // the hand against different things take turns rather than tug it
        // back and forth.
        let hover = match (self.hover, hover) {
            (Some((target, since)), _)
                if now - since < HOVER_STICK && world.hand.position.distance(target) > 2.0 =>
            {
                Some(target)
            }
            (_, Some(target)) => {
                self.hover = Some((target, now));
                Some(target)
            }
            (_, None) => {
                self.hover = None;
                None
            }
        };
        // Where a script wants the hand comes first; otherwise the hand
        // leads the creature, and nothing else may pull it off course.
        if let Some(target) = hover {
            actions.retain(|action| !matches!(action, Action::Impress(_)));
            actions.push(Action::Hover(target));
        } else if let Some(target) = lead {
            actions.retain(|action| !matches!(action, Action::PickUp(_) | Action::Impress(_)));
            actions.push(Action::Hover(target));
        }
        match fly {
            Some(target) if double_click => actions.push(Action::DoubleClick(target)),
            Some(target) => actions.push(Action::FlyTo(target)),
            None => {}
        }
        actions.dedup();
        actions
    }

    pub fn act(&mut self, host: &mut CampaignHost, actions: &[Action]) {
        let now = host.world.time;
        for action in actions {
            match action {
                Action::ReadLine => {
                    if let Some(line) = &mut host.world.dialogue.line {
                        line.read = true;
                    }
                }
                Action::FlyTo(target) => {
                    let world = &mut host.world;
                    // Approach at walking pace, as a player dragging the land.
                    let focus = world.camera.focus;
                    let step = (*target - focus).clamp_length_max(25.0);
                    world.camera.focus += step;
                    world.camera.position += step;
                    if world.camera.position.distance(*target) > 40.0 {
                        let offset =
                            (world.camera.position - world.camera.focus).normalize_or_zero();
                        world.camera.position = world.camera.focus + offset * 35.0;
                    }
                }
                Action::Click(id) => {
                    host.world.click(*id);
                    let count = self.clicks.get(id).map_or(0, |(_, count)| *count);
                    self.clicks.insert(*id, (now, count + 1));
                    let scroll = host
                        .world
                        .get(*id)
                        .is_some_and(|o| o.kind == ObjectType::Highlight);
                    if scroll && self.asked.is_none_or(|(asked, ..)| asked != *id) {
                        self.asked = Some((*id, now, None));
                    }
                    self.note(
                        &host
                            .world
                            .objects
                            .get(id)
                            .map(|o| format!("click {:?} {}", o.kind, o.id)),
                    );
                }
                Action::PickUp(id) => {
                    if host.world.pick_up(*id) {
                        self.note(&Some(format!("pick up {id}")));
                    }
                }
                Action::Drop(at) => {
                    // Carry it over at the hand's pace, then put it down.
                    let hand = &mut host.world.hand;
                    let step = (*at - hand.position).clamp_length_max(25.0);
                    hand.position += step;
                    if hand.position.distance(*at) < 0.5 {
                        let id = hand.held;
                        host.world.drop_held();
                        if let Some(id) = id {
                            self.put_down.push((id, now));
                            let tried = self.tried.entry(id).or_default();
                            if tried.iter().any(|t| t.distance(*at) < 1.0) {
                                // Every place has been tried: start over.
                                tried.clear();
                            }
                            tried.push(*at);
                        }
                        self.note(&id.map(|id| format!("drop {id} at {at}")));
                    }
                }
                Action::Throw(velocity) => host.world.throw_held(*velocity),
                Action::Rotate(degrees) => host.world.rotate_camera(*degrees),
                Action::Pitch(degrees) => host.world.pitch_camera(*degrees),
                Action::Zoom(distance) => host.world.zoom_camera(*distance),
                Action::Stroke => host.world.interact(0.5),
                Action::Keys(keys) => host.world.input.keys.clone_from(keys),
                Action::Pull => host.world.pull(3.0),
                Action::Dodge => {
                    let at = host.world.hand.position;
                    host.world.dodge(at);
                    self.punches += 1;
                    self.last_punch = now;
                }
                Action::Block => {
                    host.world.block();
                    self.last_punch = now;
                }
                Action::Punch => {
                    host.world.punch();
                    self.punches += 1;
                    self.last_punch = now;
                }
                Action::LeashToHand => {
                    host.world.leash_to_hand();
                    self.last_leash = now;
                }
                Action::TieLeash(to) => {
                    host.world.tie_leash(*to);
                }
                Action::Leash => {
                    host.world.toggle_leash();
                    self.last_leash = now;
                }
                Action::Hover(at) => {
                    let hand = &mut host.world.hand;
                    hand.position += (*at - hand.position).clamp_length_max(25.0);
                }
                Action::Impress(town) => {
                    self.last_throw = now;
                    // Put down what the hand holds with nowhere to go.
                    if host.world.hand.held.is_some() {
                        host.world.drop_held();
                    }
                    *self.impressed.entry(*town).or_default() += 1;
                    let at = host.world.position(*town);
                    let rock = host
                        .world
                        .objects
                        .values()
                        .filter(|o| {
                            o.alive
                                && o.pickupable
                                && !o.scripted
                                && matches!(o.kind, ObjectType::Rock | ObjectType::Tree)
                        })
                        .map(|o| (o.position.distance(at), o.id))
                        .filter(|(distance, _)| *distance < 400.0)
                        .min_by(|a, b| a.0.total_cmp(&b.0))
                        .map(|(_, id)| id);
                    if let Some(rock) = rock
                        && host.world.pick_up(rock)
                    {
                        host.world.hand.position = at + Vec3::Y * 40.0;
                        host.world.throw_held(Vec3::new(0.0, -10.0, 0.0));
                        self.note(&Some(format!("throw {rock} into town {town}")));
                    }
                }
                Action::EnterTemple => {
                    host.world.inside_temple = Some(now);
                    self.note(&Some("enter the temple".into()));
                }
                Action::LeaveTemple => {
                    host.world.inside_temple = None;
                    self.note(&Some("leave the temple".into()));
                }
                Action::DoubleClick(at) => {
                    host.world.double_click(*at, false);
                    self.note(&Some(format!("double click {at}")));
                }
            }
        }
    }

    fn note(&mut self, message: &Option<String>) {
        if let Some(message) = message {
            self.actions.push(message.clone());
        }
    }
}

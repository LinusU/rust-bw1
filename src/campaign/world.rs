//! The game state that challenge scripts observe and change.
//!
//! Positions use the original game coordinates: x and z across the land and
//! y up. The world is independent of rendering so the campaign can run
//! headless; the Bevy front-end mirrors it.

use std::collections::BTreeMap;

use bevy::math::{Quat, Vec2, Vec3};

use super::hand_demo::HandDemo;
use crate::legacy::Landscape;

/// Script object types (`SCRIPT_OBJECT_TYPE`), in the order the scripts use.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Default,
    serde::Serialize,
    serde::Deserialize,
)]
#[repr(u32)]
pub enum ObjectType {
    #[default]
    None = 0,
    Marker,
    Abode,
    Feature,
    Villager,
    VillagerChild,
    Animal,
    Reward,
    MobileStatic,
    Town,
    Dance,
    Flock,
    Creature,
    DeadTree,
    InfluenceRing,
    WeatherThing,
    Store,
    Timer,
    Citadel,
    WorshipSite,
    MobileObject,
    Bird,
    Tree,
    Vortex,
    SpellSeed,
    Poo,
    Whale,
    Ark,
    Ball,
    Mist,
    OneShotSpell,
    OneShotSpellInHand,
    PuzzleGame,
    Rock,
    Totem,
    Field,
    SpellDispenser,
    Highlight,
    ComputerPlayer,
    Scaffold,
    TotemStatue,
    AnimatedStatic,
    SpecialField,
    Die,
    CreatureIsleBuilding,
    Dolphin,
    Cannon,
    DumbCreature,
    Flowers,
    FemaleCreature,
}

impl ObjectType {
    /// Whether a creature eats this when it is given it.
    pub fn is_edible(self) -> bool {
        matches!(
            self,
            ObjectType::Animal
                | ObjectType::Villager
                | ObjectType::VillagerChild
                | ObjectType::Bird
        )
    }

    pub fn from_script(value: i32) -> Self {
        if (0..=49).contains(&value) {
            // SAFETY: the enum is `repr(u32)` with contiguous values 0..=49.
            unsafe { std::mem::transmute::<u32, Self>(value as u32) }
        } else {
            Self::None
        }
    }

    pub fn is_person(self) -> bool {
        matches!(self, Self::Villager | Self::VillagerChild)
    }

    pub fn is_living(self) -> bool {
        matches!(
            self,
            Self::Villager | Self::VillagerChild | Self::Animal | Self::Creature | Self::Bird
        )
    }

    /// Whether the hand can pick objects of this type up by default.
    pub fn pickupable(self) -> bool {
        matches!(
            self,
            Self::Villager
                | Self::VillagerChild
                | Self::Animal
                | Self::Rock
                | Self::MobileObject
                | Self::MobileStatic
                | Self::Tree
                | Self::Reward
                | Self::Ball
                | Self::Poo
                | Self::SpellSeed
                | Self::OneShotSpell
        )
    }

    /// Default walking speed, in game units per second.
    pub fn speed(self) -> f32 {
        match self {
            Self::Creature => 14.0,
            Self::Villager | Self::VillagerChild => 6.0,
            Self::Animal => 7.0,
            Self::Flock => 6.0,
            _ => 8.0,
        }
    }
}

/// Values given to [`World::spawn`].
#[derive(Clone, Debug)]
pub struct Spawn {
    pub kind: ObjectType,
    pub subtype: i32,
    pub position: Vec3,
    pub player: i32,
    pub name: String,
    pub scale: f32,
    pub angle: f32,
    pub built: f32,
    pub age: f32,
    pub town_index: Option<i32>,
    pub town_position: Option<Vec2>,
    pub alias: Option<ObjectType>,
}

impl Default for Spawn {
    fn default() -> Self {
        Self {
            kind: ObjectType::None,
            subtype: -1,
            position: Vec3::ZERO,
            player: 0,
            name: String::new(),
            scale: 1.0,
            angle: 0.0,
            built: 1.0,
            age: 20.0,
            town_index: None,
            town_position: None,
            alias: None,
        }
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Motion {
    pub target: Vec3,
    pub radius: f32,
    pub speed: f32,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Object {
    pub id: u32,
    pub kind: ObjectType,
    pub alias: Option<ObjectType>,
    pub subtype: i32,
    pub position: Vec3,
    pub angle: f32,
    pub scale: f32,
    pub health: f32,
    pub player: i32,
    pub name: String,
    pub age: f32,
    pub built: f32,
    pub town: Option<u32>,
    pub town_index: Option<i32>,
    pub alive: bool,
    pub active: bool,
    pub pickupable: bool,
    pub moveable: bool,
    pub indestructible: bool,
    pub scripted: bool,
    pub on_fire: bool,
    pub skeleton: bool,
    pub open: bool,
    pub motion: Option<Motion>,
    pub velocity: Vec3,
    pub script_state: i32,
    pub animation: i32,
    pub timer: Option<(f64, f32)>,
    pub highlight: Option<Highlight>,
    pub flock: Option<u32>,
    pub belief: [f32; 8],
    pub resources: [f32; 3],
    pub carrying: i32,
    pub magic: i32,
    pub created_at: f64,
    pub hit: bool,
    pub high_detail: bool,
    /// Where the land script placed it, across the land.
    pub origin: Option<Vec2>,
    /// Properties without dedicated fields, by `SCRIPT_OBJECT_PROPERTY`.
    pub properties: std::collections::HashMap<i32, f32>,
}

impl Object {
    pub fn matches(&self, kind: ObjectType, subtype: i32) -> bool {
        (self.kind == kind || self.alias == Some(kind))
            && (subtype == ANY_SUBTYPE || subtype == self.subtype)
            && self.alive
    }

    /// Whether this is a village store, where food and wood are kept.
    pub fn is_store(&self) -> bool {
        self.kind == ObjectType::Store
            || (self.kind == ObjectType::Abode && self.name.ends_with("STORAGE_PIT"))
    }

    pub fn flat(&self) -> Vec2 {
        Vec2::new(self.position.x, self.position.z)
    }
}

/// `SCRIPT_FIND_TYPE_ANY`.
pub const ANY_SUBTYPE: i32 = 5000;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Highlight {
    /// 0 bronze, 1 silver, 2 gold and so on (`HIGHLIGHT_INFO`).
    pub kind: i32,
    pub challenge: i32,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct CameraMove {
    pub from: Vec3,
    pub to: Vec3,
    pub start: f64,
    pub duration: f32,
}

impl CameraMove {
    fn at(&self, now: f64) -> (Vec3, bool) {
        if self.duration <= 0.0 {
            return (self.to, true);
        }
        let t = (((now - self.start) / self.duration as f64) as f32).clamp(0.0, 1.0);
        let eased = t * t * (3.0 - 2.0 * t);
        (self.from.lerp(self.to, eased), t >= 1.0)
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Camera {
    pub position: Vec3,
    pub focus: Vec3,
    pub position_move: Option<CameraMove>,
    pub focus_move: Option<CameraMove>,
    pub follow: Option<u32>,
    pub owner: Option<u32>,
    pub widescreen: bool,
    pub lens: f32,
}

impl Camera {
    pub fn arrived(&self) -> bool {
        self.position_move.is_none() && self.focus_move.is_none()
    }
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Line {
    pub text: i32,
    pub started: f64,
    pub read: bool,
    pub temporary: Option<String>,
    /// Whether the script asked the player to click to go on.
    pub awaits_click: bool,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Dialogue {
    pub owner: Option<u32>,
    pub line: Option<Line>,
    /// Lines the player has seen, newest last, for the on-screen log.
    pub history: Vec<i32>,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Spirit {
    pub visible: bool,
    pub pointing: Option<Vec3>,
    pub speaking: bool,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Challenge {
    pub id: i32,
    pub title: i32,
    pub quest: bool,
    pub success: f32,
    pub position: Vec3,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct ScreenText {
    pub text: String,
    /// Left, top, width and height as fractions of the screen, then the
    /// letter height as a fraction of the screen height.
    pub frame: [f32; 5],
    pub started: f64,
    pub duration: f32,
    pub permanent: bool,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Fade {
    pub target: f32,
    pub from: f32,
    pub start: f64,
    pub duration: f32,
    pub colour: [f32; 3],
}

impl Fade {
    pub fn level(&self, now: f64) -> f32 {
        if self.duration <= 0.0 {
            return self.target;
        }
        let t = (((now - self.start) / self.duration as f64) as f32).clamp(0.0, 1.0);
        self.from + (self.target - self.from) * t
    }

    pub fn finished(&self, now: f64) -> bool {
        now - self.start >= self.duration as f64 - 1e-6
    }
}

/// Things the player did since scripts last looked, gathered by the front-end
/// or the autoplayer.
#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Input {
    pub clicked: Option<u32>,
    pub keys: Vec<i32>,
    pub skip_line: bool,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Hand {
    pub position: Vec3,
    pub held: Option<u32>,
    /// Object the hand most recently released, for `GET_OBJECT_DROPPED`
    /// style checks.
    pub dropped: Option<u32>,
    /// The creature the hand is locked onto to stroke or slap it.
    pub locked: Option<u32>,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub struct World {
    pub land_name: String,
    /// Read again from the installation when a saved game is loaded.
    #[serde(skip)]
    pub landscape: Option<std::sync::Arc<Landscape>>,
    pub objects: BTreeMap<u32, Object>,
    next_id: u32,
    pub time: f64,
    pub game_hour: f32,
    pub game_time_running: bool,
    pub camera: Camera,
    pub dialogue: Dialogue,
    pub spirits: [Spirit; 3],
    pub hand: Hand,
    #[serde(skip)]
    pub input: Input,
    pub challenges: Vec<Challenge>,
    pub screen_texts: Vec<ScreenText>,
    pub fade: Fade,
    pub music: Option<i32>,
    pub pending_land: Option<String>,
    pub land_number: u32,
    pub mana: [f32; 8],
    pub player_magic: Vec<(i32, i32)>,
    pub game_speed_owner: Option<u32>,
    pub interaction: i32,
    pub creature: Option<u32>,
    /// The hand demonstration under way. A saved game forgets it, which its
    /// script takes for having finished.
    #[serde(skip)]
    pub hand_demo: Option<HandDemo>,
    /// Creatures fighting each other, in pairs.
    pub fights: Vec<(u32, u32)>,
    /// Each fighter's current move, and until when it lasts.
    pub fight_moves: BTreeMap<u32, (i32, f64)>,
    /// Blows each fighter has landed in its current fight.
    pub fight_hits: BTreeMap<u32, u32>,
    /// How often each object has done each creature action.
    #[serde(with = "super::save::pairs")]
    pub actions: BTreeMap<(u32, i32), u32>,
    /// Kinds of gate stone each plinth has received.
    pub plinths: BTreeMap<u32, std::collections::BTreeSet<i32>>,
    /// The movie the game is showing and when it started.
    pub movie: Option<(i32, f64)>,
    /// When the player went into their temple, if they are inside.
    pub inside_temple: Option<f64>,
    /// How good the player has been, from -1 (evil) to 1 (good).
    pub alignment: f32,
    /// Running totals of player camera input, read with `GET_TOTAL_EVENTS`.
    pub events: std::collections::HashMap<i32, f32>,
    /// Visual effects running on the land.
    pub effects: Vec<VisualEffect>,
    next_effect: u64,
    /// Where deleted objects from the land script stood, so a restored view
    /// leaves out their props.
    pub removed: Vec<Vec2>,
    #[serde(skip)]
    pub log: Vec<String>,
    #[serde(skip)]
    pub verbose: bool,
}

/// A particle effect from `Data/Spells/ZSpellFiles` running on the land.
/// Saved with its file by name; see [`super::save::SavedEffect`].
#[derive(Clone, Debug, serde::Serialize)]
pub struct VisualEffect {
    /// Tells effects apart, even across lands.
    pub serial: u64,
    /// The effect file, such as `SF_Smoke`.
    pub file: &'static str,
    pub position: Vec3,
    /// The object it sits on, if any.
    pub follow: Option<u32>,
    /// The object scripts hold for it; deleting that ends the effect.
    pub handle: Option<u32>,
    /// When it started.
    pub started: f64,
    /// When it starts winding down.
    pub until: f64,
    /// Where it was cast from, for those that fly or reach to `position`.
    pub from: Option<Vec3>,
    /// How strong or wide it is: a shield's radius, say.
    pub magnitude: f32,
}

/// How far one miracle moves the player's alignment.
const MIRACLE_ALIGNMENT: f32 = 0.05;
/// How far hurling a villager moves it, and how fast a throw must be to
/// count as that rather than setting them down.
const HURL_ALIGNMENT: f32 = -0.02;
const HURL_SPEED: f32 = 30.0;
/// How far a shield the player casts reaches.
const SHIELD_RADIUS: f32 = 30.0;
/// How high above the ground the hand casts a miracle from.
const HAND_HEIGHT: f32 = 25.0;
/// How long effects last that nothing ends, in seconds.
pub const EFFECT_SECONDS: f64 = 4.0;
/// How long a wound-down effect is kept for its last atoms to fade.
const EFFECT_AFTERGLOW: f64 = 20.0;

/// The human player's number.
pub const PLAYER: usize = 1;
/// How far from a town an act can impress it.
pub const IMPRESS_RADIUS: f32 = 160.0;
/// The belief a town needs in a player before it worships them.
pub const CONVERSION_BELIEF: f32 = 100.0;

/// How close to the creature food has to be put down for it to eat.
pub const FEEDING_DISTANCE: f32 = 20.0;
/// The property scripts read as a creature's energy.
pub const ENERGY: i32 = 28;

/// Creature actions that scripts count.
pub mod action {
    pub const EAT: i32 = 11;
}

/// How far the hand can be from a leashed creature before it follows.
pub const LEASH_SLACK: f32 = 15.0;
/// Property slot holding what the creature is on its way to pick up.
pub const FETCHING: i32 = 2006;
/// How close the creature gets to something to pick it up.
pub const FETCH_REACH: f32 = 8.0;
/// Beyond this the leash goes slack and the creature stays put.
pub const LEASH_REACH: f32 = 120.0;
/// How close a creature on the leash walks up to the hand.
const LEASH_STOP: f32 = LEASH_SLACK * 0.5;
/// Moves fighters make, as `GET_CREATURE_FIGHT_ACTION` reports them.
pub mod fight {
    pub const NONE: i32 = 0;
    pub const BLOCK: i32 = 1;
    pub const DODGE: i32 = 2;
    pub const STRIKE: i32 = 3;
    /// Reactions to a blow landing high, in the middle and low.
    pub const HIT_HIGH: i32 = 6;
    /// How long a move lasts, in seconds.
    pub const MOVE_TIME: f64 = 3.0;
    /// How far a dodge steps aside.
    pub const DODGE_STEP: f32 = 8.0;
}

/// Property scripts read as a fighter's remaining strength, from 0 to 1.
pub const FIGHT_HEALTH: i32 = 33;
/// Strength a fighter loses each second of a fight.
pub const FIGHT_WEAR: f32 = 0.02;
/// Strength a blow the player lands takes off the other fighter.
pub const BLOW: f32 = 0.08;
/// A fighter this weak has lost.
pub const BEATEN: f32 = 0.1;

/// Property holding how far a pullable thing stands out of the ground.
pub const PULL_HEIGHT: i32 = 19;
/// Property holding how far it can be pulled.
pub const PULL_MAX_HEIGHT: i32 = 20;
/// Property slot holding what a creature pulls up and holds.
pub const PULLING: i32 = 2007;
/// How close a creature must stand to pull something up.
pub const PULL_REACH: f32 = 15.0;
/// How fast a creature pulls, in height per second.
pub const CREATURE_PULL: f32 = 40.0;
/// How much health a resting creature regains each second.
pub const CREATURE_HEALING: f32 = 0.005;
/// How fast a released totem sinks, in height per second.
pub const SINK: f32 = 10.0;
/// How far a pullable thing can be pulled when no script says.
pub const PULL_TOP: f32 = 100.0;

/// Miracle kinds, as `OneShotSpell` subtypes.
pub mod miracle {
    pub const SHIELD: i32 = 4;
    pub const PHYSICAL_SHIELD: i32 = 5;
    pub const FOOD: i32 = 3;
}

/// Resource slots of stores and towns.
pub mod resource {
    pub const FOOD: usize = 0;
}

/// How close to a store a miracle must come down to fill it.
pub const MIRACLE_REACH: f32 = 40.0;
/// How much food a food miracle brings.
pub const MIRACLE_FOOD: f32 = 500.0;

/// How fast thrown objects fall, in game units per second squared.
pub const GRAVITY: f32 = 30.0;
/// Property slot holding what a thrown object was aimed at.
pub const THROWN_AT: i32 = 2005;

/// Property slot holding how the creature was last stroked (positive) or
/// slapped (negative).
pub const INTERACTION: i32 = 2004;

/// Mobile static subtypes of the gate stones, in plinth bit order. The
/// uncarved quarry rock, 50, becomes the third stone once carved.
pub const GATE_STONES: [i32; 3] = [49, 52, 51];
/// How close to the plinth a gate stone has to rest.
pub const PLINTH_RADIUS: f32 = 8.0;

/// How long the stand-in for a movie stays on screen.
pub const MOVIE_SECONDS: f64 = 4.0;

/// Event numbers scripts pass to `GET_TOTAL_EVENTS`.
pub mod event {
    /// Degrees the player rotated the camera around its focus.
    pub const ROTATE: i32 = 25;
    /// Degrees the player tilted the camera.
    pub const PITCH: i32 = 28;
    /// Distance the player zoomed the camera.
    pub const ZOOM: i32 = 29;
    /// Double clicks on the land that moved the camera.
    pub const DOUBLE_CLICK_LAND: i32 = 30;
    /// Double clicks on an object that moved the camera.
    pub const DOUBLE_CLICK_OBJECT: i32 = 31;
}

impl World {
    pub fn new() -> Self {
        Self {
            land_name: String::new(),
            landscape: None,
            objects: BTreeMap::new(),
            next_id: 1,
            time: 0.0,
            game_hour: 12.0,
            game_time_running: true,
            camera: Camera {
                position: Vec3::new(1500.0, 200.0, 2000.0),
                focus: Vec3::new(1600.0, 20.0, 2100.0),
                position_move: None,
                focus_move: None,
                follow: None,
                owner: None,
                widescreen: false,
                lens: 60.0,
            },
            dialogue: Dialogue::default(),
            spirits: Default::default(),
            hand: Hand {
                position: Vec3::ZERO,
                held: None,
                dropped: None,
                locked: None,
            },
            input: Input::default(),
            challenges: Vec::new(),
            screen_texts: Vec::new(),
            fade: Fade::default(),
            music: None,
            pending_land: None,
            land_number: 1,
            mana: [0.0; 8],
            player_magic: Vec::new(),
            game_speed_owner: None,
            interaction: 0,
            creature: None,
            hand_demo: None,
            plinths: BTreeMap::new(),
            actions: BTreeMap::new(),
            fights: Vec::new(),
            fight_moves: BTreeMap::new(),
            fight_hits: BTreeMap::new(),
            movie: None,
            inside_temple: None,
            alignment: 0.0,
            events: Default::default(),
            log: Vec::new(),
            verbose: false,
            effects: Vec::new(),
            next_effect: 1,
            removed: Vec::new(),
        }
    }

    /// Replaces the land and its map objects. Script-created objects that
    /// matter across lands (the player's creature) are kept.
    pub fn load_land(
        &mut self,
        name: &str,
        landscape: std::sync::Arc<Landscape>,
        spawns: Vec<Spawn>,
    ) {
        let creature = self.creature.and_then(|id| self.objects.remove(&id));
        self.objects.clear();
        self.challenges.clear();
        self.plinths.clear();
        self.fights.clear();
        self.fight_moves.clear();
        self.fight_hits.clear();
        self.screen_texts.clear();
        self.effects.clear();
        self.removed.clear();
        self.hand.held = None;
        self.land_name = name.to_owned();
        self.landscape = Some(landscape);
        let mut towns: Vec<(Vec2, u32)> = Vec::new();
        for spawn in spawns {
            let town_position = spawn.town_position;
            let kind = spawn.kind;
            let origin = Vec2::new(spawn.position.x, spawn.position.z);
            let id = self.spawn(spawn);
            self.objects.get_mut(&id).unwrap().origin = Some(origin);
            if kind == ObjectType::Town {
                let town = self.objects.get_mut(&id).unwrap();
                // Towns start out believing in whoever owns them.
                let owner = town.player.clamp(0, 7) as usize;
                if owner != 0 {
                    town.belief[owner] = CONVERSION_BELIEF;
                }
                let at = town.flat();
                towns.push((at, id));
            } else if let Some(at) = town_position
                && let Some((_, town)) = towns.iter().find(|(p, _)| p.distance(at) < 0.5)
            {
                self.objects.get_mut(&id).unwrap().town = Some(*town);
            }
        }
        if let Some(mut creature) = creature {
            creature.motion = None;
            creature.origin = None;
            let id = creature.id;
            creature.position = self.ground(self.camera.focus);
            self.objects.insert(id, creature);
        }
    }

    pub fn ground(&self, at: Vec3) -> Vec3 {
        Vec3::new(at.x, self.height(at.x, at.z), at.z)
    }

    pub fn height(&self, x: f32, z: f32) -> f32 {
        self.landscape
            .as_ref()
            .and_then(|land| land.height_at(x, z))
            .unwrap_or(0.0)
    }

    pub fn spawn(&mut self, spawn: Spawn) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        self.objects.insert(
            id,
            Object {
                id,
                kind: spawn.kind,
                alias: spawn.alias,
                subtype: spawn.subtype,
                position: spawn.position,
                angle: spawn.angle,
                scale: spawn.scale,
                health: 1.0,
                player: spawn.player,
                name: spawn.name,
                age: spawn.age,
                built: spawn.built,
                town: None,
                town_index: spawn.town_index,
                alive: true,
                active: true,
                pickupable: spawn.kind.pickupable(),
                moveable: true,
                indestructible: false,
                scripted: false,
                on_fire: false,
                skeleton: false,
                open: false,
                motion: None,
                velocity: Vec3::ZERO,
                script_state: 0,
                animation: 0,
                timer: None,
                highlight: None,
                flock: None,
                belief: [0.0; 8],
                resources: [0.0; 3],
                carrying: 0,
                magic: 0,
                created_at: self.time,
                hit: false,
                high_detail: false,
                origin: None,
                properties: Default::default(),
            },
        );
        id
    }

    pub fn create(&mut self, kind: ObjectType, subtype: i32, position: Vec3) -> u32 {
        let position = if position.y == 0.0 {
            self.ground(position)
        } else {
            position
        };
        let id = self.spawn(Spawn {
            kind,
            subtype,
            position,
            ..Spawn::default()
        });
        id
    }

    pub fn get(&self, id: u32) -> Option<&Object> {
        self.objects.get(&id).filter(|object| object.alive)
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut Object> {
        self.objects.get_mut(&id).filter(|object| object.alive)
    }

    pub fn position(&self, id: u32) -> Vec3 {
        if id == 0 {
            return Vec3::ZERO;
        }
        self.get(id).map_or(Vec3::ZERO, |object| object.position)
    }

    /// Starts the effect `file` at `position` for `seconds`, or for
    /// [`EFFECT_SECONDS`] when `seconds` is not positive.
    pub fn start_effect(
        &mut self,
        file: &'static str,
        position: Vec3,
        follow: Option<u32>,
        handle: Option<u32>,
        seconds: f32,
    ) {
        let seconds = if seconds > 0.0 {
            seconds as f64
        } else {
            EFFECT_SECONDS
        };
        self.say(format!(
            "effect {file} at {:.0},{:.0} for {seconds:.0}s",
            position.x, position.z
        ));
        self.effects.push(VisualEffect {
            serial: self.next_effect,
            file,
            position,
            follow,
            handle,
            started: self.time,
            until: self.time + seconds,
            from: None,
            magnitude: 1.0,
        });
        self.next_effect += 1;
    }

    /// Says how strong or wide the effect just started is.
    pub fn set_effect_magnitude(&mut self, magnitude: f32) {
        if magnitude > 0.0
            && let Some(effect) = self.effects.last_mut()
        {
            effect.magnitude = magnitude;
        }
    }

    /// Says where the effect just started was cast from.
    pub fn cast_effect_from(&mut self, from: Vec3) {
        if let Some(effect) = self.effects.last_mut() {
            effect.from = Some(from);
        }
    }

    pub fn delete(&mut self, id: u32) {
        if let Some(object) = self.objects.get_mut(&id) {
            object.alive = false;
            if let Some(origin) = object.origin {
                self.removed.push(origin);
            }
        }
        if self.hand.held == Some(id) {
            self.hand.held = None;
        }
        self.objects.remove(&id);
    }

    pub fn find_near(
        &self,
        kind: ObjectType,
        subtype: i32,
        at: Vec3,
        radius: f32,
        excluding_scripted: bool,
    ) -> Option<u32> {
        let at = Vec2::new(at.x, at.z);
        self.objects
            .values()
            .filter(|object| object.matches(kind, subtype))
            .filter(|object| !(excluding_scripted && object.scripted))
            .map(|object| (object.flat().distance(at), object.id))
            .filter(|(distance, _)| *distance <= radius)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, id)| id)
    }

    pub fn members(&self, container: u32) -> impl Iterator<Item = &Object> {
        self.objects.values().filter(move |object| {
            object.alive && (object.town == Some(container) || object.flock == Some(container))
        })
    }

    /// The town an object belongs to, or the nearest one.
    pub fn town_of(&self, id: u32) -> Option<u32> {
        let object = self.get(id)?;
        if object.kind == ObjectType::Town {
            return Some(id);
        }
        object.town.or_else(|| {
            self.objects
                .values()
                .filter(|town| town.kind == ObjectType::Town && town.alive)
                .min_by(|a, b| {
                    a.flat()
                        .distance(object.flat())
                        .total_cmp(&b.flat().distance(object.flat()))
                })
                .map(|town| town.id)
        })
    }

    pub fn say(&mut self, message: String) {
        if self.verbose {
            eprintln!("[{:7.1}] {message}", self.time);
        }
        self.log.push(message);
        if self.log.len() > 400 {
            self.log.drain(..200);
        }
    }

    /// The player picks up an object with the hand.
    pub fn pick_up(&mut self, id: u32) -> bool {
        // One-shot miracles are tapped, not carried.
        if self.tap_miracle(id) {
            return true;
        }
        let Some(object) = self.get_mut(id) else {
            return false;
        };
        if !object.pickupable {
            return false;
        }
        object.velocity = Vec3::ZERO;
        object.motion = None;
        let at = object.position;
        self.hand.position = at;
        self.hand.held = Some(id);
        true
    }

    /// The player puts down what the hand holds, on the ground below it.
    pub fn drop_held(&mut self) {
        let Some(id) = self.hand.held.take() else {
            return;
        };
        let at = self.ground(self.hand.position);
        if let Some(object) = self.get_mut(id) {
            object.position = at;
        }
        self.hand.dropped = Some(id);
        self.feed_creature(id);
        self.cast_miracle(id);
    }

    /// Tapping a one-shot miracle readies it in the empty hand, to be cast
    /// where the hand next lets go.
    pub fn tap_miracle(&mut self, id: u32) -> bool {
        let Some(spell) = self
            .get(id)
            .filter(|o| o.kind == ObjectType::OneShotSpell && o.pickupable)
        else {
            return false;
        };
        if self.hand.held.is_some() {
            return false;
        }
        let subtype = spell.subtype;
        let ready = self.create(ObjectType::OneShotSpell, subtype, self.hand.position);
        self.delete(id);
        self.hand.held = Some(ready);
        self.say(format!("miracle {subtype} ready in hand"));
        true
    }

    /// A miracle the hand lets go of takes effect where it comes down.
    fn cast_miracle(&mut self, id: u32) {
        let Some(spell) = self.get(id).filter(|o| o.kind == ObjectType::OneShotSpell) else {
            return;
        };
        let (subtype, at) = (spell.subtype, spell.position);
        if spell.velocity != Vec3::ZERO {
            // Thrown: it acts when it lands.
            return;
        }
        if subtype == miracle::FOOD {
            // Food fills the nearest store, or the village's if none is close.
            let store = self
                .objects
                .values()
                .filter(|o| o.alive && o.is_store())
                .map(|o| (o.position.distance(at), o.id))
                .filter(|(distance, _)| *distance < MIRACLE_REACH)
                .min_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((_, store)) = store
                && let Some(store) = self.get_mut(store)
            {
                store.resources[resource::FOOD] += MIRACLE_FOOD;
            }
        }
        let deed = super::effects::miracle_goodness(subtype) * MIRACLE_ALIGNMENT;
        self.alignment = (self.alignment + deed).clamp(-1.0, 1.0);
        if let Some(file) = super::effects::miracle(subtype) {
            self.start_effect(file, at, None, None, 0.0);
            self.cast_effect_from(at + Vec3::Y * HAND_HEIGHT);
            if subtype == miracle::SHIELD || subtype == miracle::PHYSICAL_SHIELD {
                self.set_effect_magnitude(SHIELD_RADIUS);
            }
        }
        self.say(format!("miracle {subtype} cast at {:.0},{:.0}", at.x, at.z));
        self.delete(id);
    }

    /// The player's creature eats food put down right in front of it.
    fn feed_creature(&mut self, food: u32) {
        let Some(creature) = self.creature.filter(|id| self.get(*id).is_some()) else {
            return;
        };
        let near = self.position(food).distance(self.position(creature)) < FEEDING_DISTANCE;
        // People put down in front of it are left alone; livestock is food.
        let edible = self
            .get(food)
            .is_some_and(|o| matches!(o.kind, ObjectType::Animal | ObjectType::Bird));
        if !(near && edible) {
            return;
        }
        if let Some(object) = self.get_mut(food) {
            object.alive = false;
        }
        *self.actions.entry((creature, action::EAT)).or_default() += 1;
        if let Some(creature) = self.get_mut(creature) {
            let energy = creature.properties.entry(ENERGY).or_insert(0.5);
            *energy = (*energy + 0.2).min(1.0);
        }
        self.say(format!("creature eats {food}"));
    }

    /// How often `object` has done `action`.
    pub fn action_count(&self, object: u32, action: i32) -> u32 {
        self.actions.get(&(object, action)).copied().unwrap_or(0)
    }

    /// The player throws what the hand holds.
    pub fn throw_held(&mut self, velocity: Vec3) {
        let Some(id) = self.hand.held.take() else {
            return;
        };
        let from = self.hand.position + Vec3::Y * 4.0;
        let mut hurled = false;
        if let Some(object) = self.get_mut(id) {
            object.position = from;
            object.velocity = velocity;
            hurled = object.kind == ObjectType::Villager && velocity.length() > HURL_SPEED;
        }
        if hurled {
            self.alignment = (self.alignment + HURL_ALIGNMENT).clamp(-1.0, 1.0);
        }
    }

    /// Two creatures start fighting.
    pub fn start_fight(&mut self, a: u32, b: u32) {
        if a == b || self.get(a).is_none() || self.get(b).is_none() || self.is_fighting(a) {
            return;
        }
        for id in [a, b] {
            if let Some(fighter) = self.get_mut(id) {
                fighter.properties.insert(FIGHT_HEALTH, 1.0);
            }
        }
        self.fights.push((a, b));
        self.fight_hits.remove(&a);
        self.fight_hits.remove(&b);
        self.say(format!("{a} fights {b}"));
    }

    pub fn is_fighting(&self, id: u32) -> bool {
        self.fights.iter().any(|(a, b)| *a == id || *b == id)
    }

    /// The player's creature lands a blow on whoever it is fighting.
    pub fn punch(&mut self) {
        let Some(creature) = self.creature else {
            return;
        };
        let Some(opponent) = self.opponent(creature) else {
            return;
        };
        let hits = self.fight_hits.entry(creature).or_default();
        *hits += 1;
        // The blow lands high, in the middle or low in turn.
        let reaction = fight::HIT_HIGH + (*hits % 3) as i32;
        let until = self.time + fight::MOVE_TIME;
        self.fight_moves.insert(creature, (fight::STRIKE, until));
        self.fight_moves.insert(opponent, (reaction, until));
        if let Some(object) = self.get_mut(opponent) {
            let health = object.properties.entry(FIGHT_HEALTH).or_insert(1.0);
            *health = (*health - BLOW).max(0.0);
        }
    }

    /// The player's creature blocks the blows coming at it.
    pub fn block(&mut self) {
        if let Some(creature) = self.creature.filter(|id| self.is_fighting(*id)) {
            let until = self.time + fight::MOVE_TIME;
            self.fight_moves.insert(creature, (fight::BLOCK, until));
        }
    }

    /// The player's creature steps aside, towards `to`.
    pub fn dodge(&mut self, to: Vec3) {
        let Some(creature) = self.creature.filter(|id| self.is_fighting(*id)) else {
            return;
        };
        let until = self.time + fight::MOVE_TIME;
        self.fight_moves.insert(creature, (fight::DODGE, until));
        if let Some(object) = self.get_mut(creature) {
            let from = object.position;
            let step = (to - from).with_y(0.0).clamp_length_max(fight::DODGE_STEP);
            object.motion = Some(Motion {
                target: from + step,
                radius: 1.0,
                speed: object.kind.speed(),
            });
        }
    }

    /// A fighter starts a move, as scripts queue for the creatures they
    /// control.
    pub fn queue_fight_move(&mut self, id: u32, action: i32) {
        let until = self.time + fight::MOVE_TIME;
        self.fight_moves.insert(id, (action, until));
    }

    /// What a fighter is doing in its fight right now.
    pub fn fight_action(&self, id: u32) -> i32 {
        self.fight_moves
            .get(&id)
            .filter(|(_, until)| *until > self.time)
            .map_or(fight::NONE, |(action, _)| *action)
    }

    /// Whoever `id` is fighting.
    pub fn opponent(&self, id: u32) -> Option<u32> {
        self.fights
            .iter()
            .find_map(|(a, b)| (*a == id).then_some(*b).or((*b == id).then_some(*a)))
    }

    /// Fighters wear each other down until one is beaten.
    fn update_fights(&mut self, seconds: f32) {
        let fights = std::mem::take(&mut self.fights);
        for (a, b) in fights {
            let mut beaten = None;
            for id in [a, b] {
                match self.get_mut(id) {
                    Some(fighter) => {
                        let health = fighter.properties.entry(FIGHT_HEALTH).or_insert(1.0);
                        *health = (*health - FIGHT_WEAR * seconds).max(0.0);
                        if *health < BEATEN {
                            beaten = Some(id);
                        }
                    }
                    None => beaten = Some(id),
                }
            }
            match beaten {
                Some(loser) => self.say(format!("{loser} loses the fight")),
                None => self.fights.push((a, b)),
            }
        }
    }

    /// Throws `id` from `from` so that it lands on `target`, knocking it
    /// over.
    pub fn throw_at(&mut self, id: u32, from: Vec3, target: u32) {
        const FLIGHT: f32 = 1.5;
        let to = self.position(target);
        let offset = to - from;
        let velocity = Vec3::new(
            offset.x / FLIGHT,
            (offset.y + 0.5 * GRAVITY * FLIGHT * FLIGHT) / FLIGHT,
            offset.z / FLIGHT,
        );
        if let Some(object) = self.get_mut(id) {
            object.position = from;
            object.velocity = velocity;
            object.properties.insert(THROWN_AT, target as f32);
        }
    }

    /// Puzzle state the game keeps on some objects. The gate stone plinth
    /// lights a bit for each kind of gate stone it has received; scripts may
    /// take the stones away once they are in place.
    pub fn info_bits(&mut self, id: u32) -> f32 {
        let Some(plinth) = self.get(id).filter(|o| o.name.contains("Plinth")) else {
            return 0.0;
        };
        let at = plinth.flat();
        let arrived: Vec<i32> = self
            .objects
            .values()
            .filter(|stone| {
                stone.alive
                    && GATE_STONES.contains(&stone.subtype)
                    && (stone.kind == ObjectType::MobileStatic
                        || stone.alias == Some(ObjectType::MobileStatic))
                    && Some(stone.id) != self.hand.held
                    && stone.velocity == Vec3::ZERO
                    && stone.flat().distance(at) < PLINTH_RADIUS
            })
            .map(|stone| stone.subtype)
            .collect();
        let received = self.plinths.entry(id).or_default();
        received.extend(arrived);
        GATE_STONES
            .iter()
            .enumerate()
            .filter(|(_, subtype)| received.contains(*subtype))
            .map(|(bit, _)| (1 << bit) as f32)
            .sum()
    }

    /// Something `player` did at `at` impressed the towns nearby, raising
    /// their belief in that player. A town changes sides once its belief in
    /// the player passes [`CONVERSION_BELIEF`] and beats its belief in its
    /// current owner.
    pub fn impress(&mut self, player: usize, at: Vec3, amount: f32) {
        let flat = Vec2::new(at.x, at.z);
        let towns: Vec<u32> = self
            .objects
            .values()
            .filter(|object| object.kind == ObjectType::Town && object.alive)
            .filter(|town| town.flat().distance(flat) < IMPRESS_RADIUS)
            .map(|town| town.id)
            .collect();
        for id in towns {
            let Some(town) = self.objects.get_mut(&id) else {
                continue;
            };
            let falloff = 1.0 - town.flat().distance(flat) / IMPRESS_RADIUS;
            town.belief[player] += amount * falloff;
            let owner = town.player.clamp(0, 7) as usize;
            let converts = owner != player
                && town.belief[player] >= CONVERSION_BELIEF
                && town.belief[player] > town.belief[owner];
            if converts {
                town.player = player as i32;
                let name = town.name.clone();
                for member in self.objects.values_mut() {
                    if member.town == Some(id) {
                        member.player = player as i32;
                    }
                }
                self.say(format!(
                    "the town {name} ({id}) now worships player {player}"
                ));
            }
        }
    }

    pub fn add_event(&mut self, event: i32, amount: f32) {
        *self.events.entry(event).or_default() += amount.abs();
    }

    /// The player turns the camera around its focus.
    pub fn rotate_camera(&mut self, degrees: f32) {
        let camera = &mut self.camera;
        let offset = camera.position - camera.focus;
        let turned = Quat::from_rotation_y(degrees.to_radians()) * offset;
        camera.position = camera.focus + turned;
        self.add_event(event::ROTATE, degrees);
    }

    /// The player tilts the camera up or down around its focus.
    pub fn pitch_camera(&mut self, degrees: f32) {
        let camera = &mut self.camera;
        let offset = camera.position - camera.focus;
        let flat = Vec2::new(offset.x, offset.z).length();
        let pitch = (offset.y.atan2(flat) + degrees.to_radians()).clamp(0.1, 1.5);
        let length = offset.length();
        let heading = Vec2::new(offset.x, offset.z).normalize_or(Vec2::X);
        camera.position = camera.focus
            + Vec3::new(
                heading.x * pitch.cos(),
                pitch.sin(),
                heading.y * pitch.cos(),
            ) * length;
        self.add_event(event::PITCH, degrees);
    }

    /// The player moves the camera towards or away from its focus.
    pub fn zoom_camera(&mut self, distance: f32) {
        let camera = &mut self.camera;
        let offset = camera.position - camera.focus;
        let length = (offset.length() - distance).clamp(10.0, 2000.0);
        camera.position = camera.focus + offset.normalize_or(Vec3::Y) * length;
        self.add_event(event::ZOOM, distance);
    }

    /// The player clicks an object. Clicking their creature locks the hand
    /// onto it, ready to stroke or slap; clicking anything else lets go.
    ///
    /// Returns whether the click went to the leashed creature, which then
    /// goes to pick the object up.
    pub fn click(&mut self, id: u32) -> bool {
        use super::creature::{LEASHED_TO, LEASHED_TO_HAND};
        self.input.clicked = Some(id);
        if self.tap_miracle(id) {
            return true;
        }
        self.hand.locked = (Some(id) == self.creature || self.is_pullable(id)).then_some(id);
        // The creature lets go of whatever it held up when the hand takes it.
        if Some(id) == self.creature
            && let Some(creature) = self.get_mut(id)
        {
            creature.properties.remove(&PULLING);
        }
        let Some(creature) = self.creature.filter(|creature| *creature != id) else {
            return false;
        };
        let leashed = self
            .get(creature)
            .is_some_and(|o| o.properties.get(&LEASHED_TO) == Some(&LEASHED_TO_HAND));
        let under_hand = self.position(id).distance(self.hand.position) < FETCH_REACH * 1.5;
        let fetchable = under_hand && self.get(id).is_some_and(|o| o.pickupable);
        if !(leashed && fetchable) {
            return false;
        }
        let at = self.position(id);
        if let Some(object) = self.get_mut(creature) {
            object.properties.insert(FETCHING, id as f32);
            object.motion = Some(Motion {
                target: at,
                radius: FETCH_REACH * 0.5,
                speed: object.kind.speed(),
            });
        }
        true
    }

    /// Strokes (positive) or slaps (negative) the creature the hand is
    /// locked onto.
    pub fn interact(&mut self, magnitude: f32) {
        if let Some(id) = self.hand.locked
            && let Some(creature) = self.get_mut(id)
        {
            creature
                .properties
                .insert(INTERACTION, magnitude.clamp(-1.0, 1.0));
        }
    }

    /// Whether the hand can grab `id` and pull it out of the ground, as
    /// with totems.
    pub fn is_pullable(&self, id: u32) -> bool {
        self.get(id).is_some_and(|o| o.kind == ObjectType::Totem)
    }

    /// Whether the hand or a creature holds `id`.
    pub fn is_held_interaction(&self, id: u32) -> bool {
        self.hand.locked == Some(id) || self.creature_pulling(id).is_some()
    }

    /// The creature pulling up and holding `id`, if one is.
    fn creature_pulling(&self, id: u32) -> Option<u32> {
        self.objects
            .values()
            .find(|o| {
                o.alive
                    && o.kind == ObjectType::Creature
                    && o.properties.get(&PULLING) == Some(&(id as f32))
            })
            .map(|o| o.id)
    }

    /// Creatures next to what they were told to pull up raise it; what
    /// nobody holds sinks back into the ground.
    fn update_pulling(&mut self, seconds: f32) {
        let sinking: Vec<u32> = self
            .objects
            .values()
            .filter(|o| o.alive && o.kind == ObjectType::Totem)
            .map(|o| o.id)
            .filter(|id| !self.is_held_interaction(*id))
            .collect();
        for id in sinking {
            if let Some(height) = self
                .get_mut(id)
                .and_then(|o| o.properties.get_mut(&PULL_HEIGHT))
            {
                *height = (*height - SINK * seconds).max(0.0);
            }
        }
        let pulls: Vec<(u32, u32)> = self
            .objects
            .values()
            .filter(|o| o.alive && o.kind == ObjectType::Creature)
            .filter_map(|o| Some((o.id, *o.properties.get(&PULLING)? as u32)))
            .collect();
        for (creature, target) in pulls {
            let at = self.position(target);
            if self.position(creature).distance(at) > PULL_REACH {
                if let Some(object) = self.get_mut(creature)
                    && object.motion.is_none()
                {
                    object.motion = Some(Motion {
                        target: at,
                        radius: PULL_REACH * 0.5,
                        speed: object.kind.speed(),
                    });
                }
                continue;
            }
            if let Some(object) = self.get_mut(target) {
                let top = object
                    .properties
                    .get(&PULL_MAX_HEIGHT)
                    .copied()
                    .unwrap_or(PULL_TOP);
                let height = object.properties.entry(PULL_HEIGHT).or_insert(0.0);
                *height = (*height + CREATURE_PULL * seconds).min(top);
            }
        }
    }

    /// Pulls what the hand is locked onto up out of the ground.
    pub fn pull(&mut self, amount: f32) {
        let Some(id) = self.hand.locked.filter(|id| self.is_pullable(*id)) else {
            return;
        };
        if let Some(object) = self.get_mut(id) {
            let top = object
                .properties
                .get(&PULL_MAX_HEIGHT)
                .copied()
                .unwrap_or(PULL_TOP);
            let height = object.properties.entry(PULL_HEIGHT).or_insert(0.0);
            *height = (*height + amount).min(top);
        }
    }

    /// The player puts the leash on their creature, or takes it off. A
    /// leashed creature follows the hand.
    pub fn toggle_leash(&mut self) {
        use super::creature::{LEASHED_TO, LEASHED_TO_HAND};
        let Some(id) = self.creature else {
            return;
        };
        let Some(creature) = self.get_mut(id) else {
            return;
        };
        if creature.properties.remove(&LEASHED_TO).is_none() {
            creature.properties.insert(LEASHED_TO, LEASHED_TO_HAND);
        }
    }

    /// The player takes the creature by the leash, untying it from whatever
    /// it was tied to.
    pub fn leash_to_hand(&mut self) {
        use super::creature::{LEASHED_TO, LEASHED_TO_HAND};
        if let Some(id) = self.creature
            && let Some(creature) = self.get_mut(id)
        {
            creature.properties.insert(LEASHED_TO, LEASHED_TO_HAND);
        }
    }

    /// The player ties the leash held in the hand to an object, so the
    /// creature stays by it. Returns whether the leash was tied.
    pub fn tie_leash(&mut self, to: u32) -> bool {
        use super::creature::{LEASHED_TO, LEASHED_TO_HAND};
        let Some(creature) = self.creature.filter(|creature| *creature != to) else {
            return false;
        };
        if self.get(to).is_none() {
            return false;
        }
        let Some(object) = self.get_mut(creature) else {
            return false;
        };
        if object.properties.get(&LEASHED_TO) != Some(&LEASHED_TO_HAND) {
            return false;
        }
        object.properties.insert(LEASHED_TO, to as f32);
        true
    }

    /// The player double-clicks to send the camera to a place.
    pub fn double_click(&mut self, at: Vec3, on_object: bool) {
        let shift = at - self.camera.focus;
        self.camera.focus += shift;
        self.camera.position += shift;
        self.add_event(
            if on_object {
                event::DOUBLE_CLICK_OBJECT
            } else {
                event::DOUBLE_CLICK_LAND
            },
            1.0,
        );
    }

    /// Moves objects, cameras and fades forward.
    pub fn update(&mut self, seconds: f32) {
        self.time += seconds as f64;
        if self.game_time_running {
            self.game_hour = (self.game_hour + seconds / 60.0) % 24.0;
        }
        let now = self.time;
        for effect in &mut self.effects {
            let ended = [effect.handle, effect.follow]
                .into_iter()
                .flatten()
                .any(|id| !self.objects.contains_key(&id));
            if ended {
                effect.until = effect.until.min(now);
            }
            if let Some(position) = effect.follow.and_then(|id| self.objects.get(&id)) {
                effect.position = position.position;
            }
        }
        self.effects
            .retain(|effect| now < effect.until + EFFECT_AFTERGLOW);
        if let Some(mv) = &self.camera.position_move {
            let (at, done) = mv.at(now);
            self.camera.position = at;
            if done {
                self.camera.position_move = None;
            }
        }
        if let Some(mv) = &self.camera.focus_move {
            let (at, done) = mv.at(now);
            self.camera.focus = at;
            if done {
                self.camera.focus_move = None;
            }
        }
        if let Some(target) = self.camera.follow
            && let Some(object) = self.get(target)
        {
            self.camera.focus = object.position;
        }
        if let Some(demo) = &mut self.hand_demo {
            demo.advance(seconds);
            let frame = demo.frame();
            // The recording takes the camera.
            self.camera.position = frame.camera;
            self.camera.focus = frame.focus;
            self.camera.position_move = None;
            self.camera.focus_move = None;
            if demo.finished() {
                self.hand_demo = None;
            }
        }
        let held = self.hand.held;
        let landscape = self.landscape.clone();
        let height = |x: f32, z: f32| {
            landscape
                .as_ref()
                .and_then(|land| land.height_at(x, z))
                .unwrap_or(0.0)
        };
        // A creature sent to fetch something picks it up once it is there,
        // and carries what it holds.
        if let Some(creature) = self.creature
            && let Some(fetching) = self
                .get(creature)
                .and_then(|o| o.properties.get(&FETCHING).copied())
        {
            let item = fetching as u32;
            let reached = self.position(item).distance(self.position(creature)) < FETCH_REACH;
            if reached || self.get(item).is_none() {
                if let Some(object) = self.objects.get_mut(&creature) {
                    object.properties.remove(&FETCHING);
                    if reached {
                        object.properties.insert(super::creature::CARRIED, fetching);
                        object.motion = None;
                    }
                }
                if reached {
                    self.say(format!("creature picks up {item}"));
                }
            }
        }
        let carried: Vec<(u32, Vec3)> = self
            .objects
            .values()
            .filter(|o| o.kind == ObjectType::Creature && o.alive)
            .filter_map(|o| {
                let item = *o.properties.get(&super::creature::CARRIED)? as u32;
                (item != 0).then_some((item, o.position + Vec3::Y * 8.0))
            })
            .collect();
        for (item, at) in carried {
            if let Some(object) = self.objects.get_mut(&item) {
                object.position = at;
                object.motion = None;
            }
        }
        // A creature on the leash walks after the hand.
        let hand = self.hand.position;
        if let Some(creature) = self.creature
            && let Some(object) = self.objects.get_mut(&creature)
            && object.properties.get(&super::creature::LEASHED_TO)
                == Some(&super::creature::LEASHED_TO_HAND)
            && object.velocity == Vec3::ZERO
            && !object.properties.contains_key(&FETCHING)
            && !object.properties.contains_key(&PULLING)
            && object.position.distance(hand) > LEASH_SLACK
            && object.position.distance(hand) < LEASH_REACH
            // A walk a script ordered comes before the leash.
            && object.motion.as_ref().is_none_or(|m| m.radius == LEASH_STOP)
        {
            object.motion = Some(Motion {
                target: hand,
                radius: LEASH_STOP,
                speed: object.kind.speed(),
            });
        }
        self.update_fights(seconds);
        self.update_pulling(seconds);
        // Creatures out of a fight recover their health.
        let fighting: Vec<u32> = self.fights.iter().flat_map(|(a, b)| [*a, *b]).collect();
        for object in self.objects.values_mut() {
            if object.alive
                && object.kind == ObjectType::Creature
                && object.health < 1.0
                && !fighting.contains(&object.id)
            {
                object.health = (object.health + CREATURE_HEALING * seconds).min(1.0);
            }
        }
        let mut flocks: Vec<(u32, Vec3)> = Vec::new();
        let mut landings: Vec<(Vec3, f32)> = Vec::new();
        let mut knocked: Vec<(u32, Vec3)> = Vec::new();
        let mut cast: Vec<u32> = Vec::new();
        for object in self.objects.values_mut() {
            if Some(object.id) == held {
                continue;
            }
            if object.velocity != Vec3::ZERO {
                object.velocity.y -= GRAVITY * seconds;
                object.position += object.velocity * seconds;
                let ground = height(object.position.x, object.position.z);
                if object.position.y <= ground {
                    let impact = object.velocity.length();
                    object.position.y = ground;
                    object.velocity = Vec3::ZERO;
                    object.hit = true;
                    landings.push((object.position, impact * object.scale.max(0.5)));
                    if let Some(target) = object.properties.remove(&THROWN_AT) {
                        knocked.push((target as u32, object.position));
                    }
                    if object.kind == ObjectType::OneShotSpell {
                        cast.push(object.id);
                    }
                }
                continue;
            }
            if let Some(motion) = &object.motion {
                let flat = Vec2::new(object.position.x, object.position.z);
                let target = Vec2::new(motion.target.x, motion.target.z);
                let offset = target - flat;
                let distance = offset.length();
                let step = motion.speed * seconds;
                if motion.radius < 1.0 && distance <= step {
                    // Scripts wait for exact arrival at small radii.
                    object.position = motion.target;
                    object.motion = None;
                } else if distance <= motion.radius {
                    object.motion = None;
                } else {
                    let next = flat + offset / distance * step.min(distance);
                    object.angle = offset.x.atan2(offset.y);
                    object.position = Vec3::new(next.x, height(next.x, next.y), next.y);
                }
            }
            if object.kind == ObjectType::Flock {
                flocks.push((object.id, object.position));
            }
        }
        // Flock members trail their flock.
        for (flock, at) in flocks {
            for object in self.objects.values_mut() {
                if object.flock == Some(flock) && object.motion.is_none() {
                    let flat = Vec2::new(object.position.x, object.position.z);
                    let target = Vec2::new(at.x, at.z);
                    if flat.distance(target) > 12.0 {
                        object.motion = Some(Motion {
                            target: at,
                            radius: 6.0,
                            speed: object.kind.speed(),
                        });
                    }
                }
            }
        }
        if let Some(id) = held
            && let Some(object) = self.objects.get_mut(&id)
        {
            object.position = self.hand.position + Vec3::Y * 4.0;
        }
        for id in cast {
            self.cast_miracle(id);
        }
        // Whatever a thrown object was aimed at is knocked off its feet.
        for (target, at) in knocked {
            if let Some(object) = self.get_mut(target)
                && object.position.distance(at) < 10.0
                && object.velocity == Vec3::ZERO
            {
                object.velocity = Vec3::new(0.0, 12.0, 0.0);
                object.motion = None;
            }
        }
        for (at, impact) in landings {
            // A thrown object crashing down near people impresses them.
            self.impress(PLAYER, at, 2.0 + impact * 0.05);
        }
        if self
            .movie
            .is_some_and(|(_, started)| now - started > MOVIE_SECONDS)
        {
            self.movie = None;
        }
        self.screen_texts
            .retain(|text| text.permanent || now - text.started < text.duration as f64);
    }
}

impl Default for World {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn impressive_acts_win_over_a_town() {
        let mut world = World::new();
        let town = world.spawn(Spawn {
            kind: ObjectType::Town,
            player: 2,
            position: Vec3::new(100.0, 0.0, 100.0),
            ..Spawn::default()
        });
        world.objects.get_mut(&town).unwrap().belief[2] = CONVERSION_BELIEF;
        let house = world.spawn(Spawn {
            kind: ObjectType::Abode,
            player: 2,
            position: Vec3::new(105.0, 0.0, 100.0),
            ..Spawn::default()
        });
        world.objects.get_mut(&house).unwrap().town = Some(town);
        // Far away acts do nothing.
        world.impress(PLAYER, Vec3::new(1000.0, 0.0, 1000.0), 500.0);
        assert_eq!(world.objects[&town].player, 2);
        for _ in 0..20 {
            world.impress(PLAYER, Vec3::new(110.0, 0.0, 100.0), 10.0);
        }
        assert_eq!(world.objects[&town].player, PLAYER as i32);
        assert_eq!(world.objects[&house].player, PLAYER as i32);
    }

    #[test]
    fn hurling_a_villager_is_cruel_but_setting_one_down_is_not() {
        let mut world = World::new();
        let villager = world.spawn(Spawn {
            kind: ObjectType::Villager,
            ..Spawn::default()
        });
        world.hand.held = Some(villager);
        world.throw_held(Vec3::new(0.0, -10.0, 0.0));
        assert_eq!(world.alignment, 0.0);
        world.hand.held = Some(villager);
        world.throw_held(Vec3::new(40.0, 20.0, 0.0));
        assert_eq!(world.alignment, HURL_ALIGNMENT);
    }

    #[test]
    fn a_thrown_rock_impresses_the_town_it_lands_in() {
        let mut world = World::new();
        let town = world.spawn(Spawn {
            kind: ObjectType::Town,
            position: Vec3::new(100.0, 0.0, 100.0),
            ..Spawn::default()
        });
        let rock = world.spawn(Spawn {
            kind: ObjectType::Rock,
            position: Vec3::new(300.0, 0.0, 300.0),
            ..Spawn::default()
        });
        assert!(world.pick_up(rock));
        world.hand.position = Vec3::new(100.0, 40.0, 100.0);
        world.throw_held(Vec3::new(0.0, -10.0, 0.0));
        for _ in 0..50 {
            world.update(0.1);
        }
        assert!(
            world.objects[&rock]
                .position
                .distance(Vec3::new(100.0, 0.0, 100.0))
                < 1.0
        );
        assert!(world.objects[&town].belief[PLAYER] > 2.0);
    }
}

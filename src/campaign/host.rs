//! Native functions for challenge scripts, implemented over [`World`].
//!
//! Functions with no lasting effect on play (music, lighting, sound and
//! similar presentation) are accepted and recorded but change nothing.

use std::collections::BTreeMap;

use bevy::math::{Vec2, Vec3};

use super::{
    effects,
    hand_demo::{HandDemo, Recording},
    text::TextTable,
    world::{CameraMove, Challenge, Fade, Highlight, Line, Motion, ObjectType, ScreenText, World},
};
use crate::lhvm::{Host, NATIVES, NativeContext, Request, Value, vm::TaskId};

/// Property numbers used by `GET_PROPERTY` and `SET_PROPERTY` in 1.x.
pub mod property {
    pub const HEALTH: i32 = 1;
    pub const ANGLE: i32 = 2;
    pub const FLYING: i32 = 5;
    pub const DROWNING: i32 = 6;
    pub const MOVING: i32 = 7;
    pub const SCALE: i32 = 8;
    pub const IN_HAND: i32 = 9;
    pub const RUNNING_SPEED: i32 = 11;
    pub const DEFAULT_SPEED: i32 = 12;
    pub const DEATH: i32 = 13;
    pub const THING_TYPE: i32 = 14;
    pub const AGE: i32 = 16;
    pub const HEIGHT: i32 = 19;
    pub const MAX_HEIGHT: i32 = 20;
    pub const PLAYER: i32 = 21;
    pub const BUILT: i32 = 22;
    pub const X: i32 = 23;
    pub const Y: i32 = 24;
    pub const Z: i32 = 25;
    pub const ENERGY: i32 = 28;
    pub const CAN_GO_THROUGH_VORTEX: i32 = 36;
}

/// Seconds a dialogue line stays up when nobody dismisses it.
pub fn reading_time(text: &str) -> f64 {
    (1.5 + text.chars().count() as f64 * 0.055).min(12.0)
}

pub struct CampaignHost {
    pub world: World,
    pub text: TextTable,
    /// Calls to functions without an implementation, by name.
    pub unimplemented: BTreeMap<&'static str, u32>,
    /// Natives each task called during the last tick, for diagnostics and
    /// the autoplayer.
    pub polls: BTreeMap<TaskId, Vec<(usize, Vec<Value>)>>,
    pub record_polls: bool,
    /// The installation lands are loaded from, when scripts change land.
    pub install: Option<std::path::PathBuf>,
    /// Lands entered while scripts ran.
    pub entered: Vec<String>,
    pub(super) rng: u64,
}

fn vec3(args: &[Value], at: usize) -> Vec3 {
    Vec3::new(args[at].float(), args[at + 1].float(), args[at + 2].float())
}

fn cells(v: Vec3) -> Vec<Value> {
    vec![Value::Coord(v.x), Value::Coord(v.y), Value::Coord(v.z)]
}

fn object(id: u32) -> Vec<Value> {
    vec![Value::Object(id)]
}

fn boolean(value: bool) -> Vec<Value> {
    vec![Value::Bool(value)]
}

fn float(value: f32) -> Vec<Value> {
    vec![Value::Float(value)]
}

impl CampaignHost {
    /// Lets `LOAD_MAP` load lands from `install` at once, so the scripts
    /// that follow it see the new land.
    pub fn with_install(mut self, install: &std::path::Path) -> Self {
        self.install = Some(install.to_owned());
        self
    }

    pub fn new(world: World, text: TextTable) -> Self {
        Self {
            world,
            text,
            unimplemented: BTreeMap::new(),
            polls: BTreeMap::new(),
            install: None,
            entered: Vec::new(),
            record_polls: false,
            rng: 0x2545_f491_4f6c_dd1d,
        }
    }

    fn random(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 40) as f32 / (1u64 << 24) as f32
    }

    pub fn text_of(&self, id: i32) -> String {
        self.text
            .get(id)
            .map(|entry| entry.text.clone())
            .unwrap_or_else(|| format!("<text {id}>"))
    }

    /// Whether the current dialogue line is done: read by the player or shown
    /// long enough.
    pub fn line_finished(&self) -> bool {
        match &self.world.dialogue.line {
            None => true,
            Some(line) => {
                line.read || {
                    let text = line
                        .temporary
                        .clone()
                        .unwrap_or_else(|| self.text_of(line.text));
                    self.world.time - line.started >= reading_time(&text)
                }
            }
        }
    }

    /// Releases locks held by tasks that no longer run.
    pub fn release_dead(&mut self, alive: impl Fn(TaskId) -> bool) {
        let world = &mut self.world;
        if world.dialogue.owner.is_some_and(|task| !alive(task)) {
            world.dialogue.owner = None;
            world.dialogue.line = None;
        }
        if world.camera.owner.is_some_and(|task| !alive(task)) {
            world.camera.owner = None;
            world.camera.widescreen = false;
        }
        if world.game_speed_owner.is_some_and(|task| !alive(task)) {
            world.game_speed_owner = None;
        }
    }

    pub fn property(&self, prop: i32, id: u32) -> f32 {
        use property::*;
        let world = &self.world;
        let Some(object) = world.get(id) else {
            return 0.0;
        };
        match prop {
            HEALTH => object.health,
            ANGLE => object.angle,
            FLYING => (object.velocity != Vec3::ZERO) as u8 as f32,
            MOVING => object.motion.is_some() as u8 as f32,
            SCALE => object.scale,
            IN_HAND => (world.hand.held == Some(id)) as u8 as f32,
            THING_TYPE => object.kind as u32 as f32,
            AGE => object.age,
            PLAYER => object.player as f32,
            BUILT => object.built,
            X => object.position.x,
            // A challenge scroll's height is how high it floats.
            Y if object.kind == ObjectType::Highlight => {
                object.position.y - world.height(object.position.x, object.position.z)
            }
            Y => object.position.y,
            Z => object.position.z,
            DEATH => (!object.alive) as u8 as f32,
            HEIGHT => object
                .properties
                .get(&HEIGHT)
                .copied()
                .unwrap_or(object.scale * 10.0),
            CAN_GO_THROUGH_VORTEX => object.properties.get(&prop).copied().unwrap_or(1.0),
            MAX_HEIGHT => object
                .properties
                .get(&prop)
                .copied()
                .unwrap_or(super::world::PULL_TOP),
            RUNNING_SPEED | DEFAULT_SPEED => object
                .properties
                .get(&prop)
                .copied()
                .unwrap_or(object.kind.speed()),
            ENERGY => object.properties.get(&prop).copied().unwrap_or(1.0),
            _ => object.properties.get(&prop).copied().unwrap_or(0.0),
        }
    }

    fn set_property(&mut self, prop: i32, id: u32, value: f32) {
        use property::*;
        let held = self.world.hand.held;
        let players_creature = self.world.creature == Some(id);
        let ground = self.world.get(id).map_or(0.0, |object| {
            self.world.height(object.position.x, object.position.z)
        });
        let Some(object) = self.world.get_mut(id) else {
            return;
        };
        match prop {
            HEALTH => {
                object.health = value;
                // The player's creature faints after a lost fight; it lives on.
                if value <= 0.0
                    && object.kind.is_living()
                    && !object.indestructible
                    && !players_creature
                {
                    object.alive = false;
                }
            }
            ANGLE => object.angle = value,
            SCALE => object.scale = value,
            AGE => object.age = value,
            PLAYER => object.player = value as i32,
            BUILT => object.built = value,
            X => object.position.x = value,
            Y if object.kind == ObjectType::Highlight => object.position.y = ground + value,
            Y => object.position.y = value,
            Z => object.position.z = value,
            IN_HAND => {
                if value == 0.0 && held == Some(id) {
                    self.world.hand.held = None;
                }
            }
            _ => {
                object.properties.insert(prop, value);
            }
        }
    }

    fn find(&self, kind: i32, subtype: i32, at: Vec3, radius: f32, excluding: bool) -> u32 {
        self.world
            .find_near(
                ObjectType::from_script(kind),
                subtype,
                at,
                radius,
                excluding,
            )
            .unwrap_or(0)
    }

    fn find_in(
        &self,
        kind: i32,
        subtype: i32,
        container: u32,
        near: Option<(Vec3, f32)>,
        excluding: bool,
    ) -> u32 {
        let kind = ObjectType::from_script(kind);
        let near_flat = near.map(|(at, radius)| (Vec2::new(at.x, at.z), radius));
        self.world
            .members(container)
            .filter(|object| object.matches(kind, subtype))
            .filter(|object| !(excluding && (object.scripted || object.flock.is_some())))
            .filter(|object| {
                near_flat.is_none_or(|(at, radius)| object.flat().distance(at) <= radius)
            })
            .map(|object| object.id)
            .next()
            .unwrap_or(0)
    }

    fn start_move(&mut self, id: u32, target: Vec3, radius: f32) {
        let world = &mut self.world;
        let target = if target.y == 0.0 {
            world.ground(target)
        } else {
            target
        };
        if let Some(object) = world.get_mut(id) {
            let speed = object
                .properties
                .get(&property::RUNNING_SPEED)
                .copied()
                .filter(|speed| *speed > 0.1)
                .unwrap_or(object.kind.speed());
            object.motion = Some(Motion {
                target,
                radius,
                speed: speed.clamp(1.0, 60.0),
            });
        }
    }

    fn camera_move(&mut self, focus: bool, to: Vec3, seconds: f32) {
        let camera = &mut self.world.camera;
        let mv = CameraMove {
            from: if focus { camera.focus } else { camera.position },
            to,
            start: self.world.time,
            duration: seconds.max(0.0),
        };
        if focus {
            camera.focus_move = Some(mv);
        } else {
            camera.position_move = Some(mv);
        }
    }

    fn snapshot(&mut self, args: &[Value], fixed: usize) {
        let challenge = args[args.len() - 1].int();
        let (quest, position, success, title) = if fixed == 11 {
            (
                args[0].truthy(),
                vec3(args, 1),
                args[7].float(),
                args[9].int(),
            )
        } else {
            (false, Vec3::ZERO, args[0].float(), args[2].int())
        };
        let existing = self.world.challenges.iter_mut().find(|c| c.id == challenge);
        match existing {
            Some(entry) => {
                entry.success = success;
                entry.title = title;
                if fixed == 11 {
                    entry.quest = quest;
                    entry.position = position;
                }
            }
            None => {
                let title_text = self.text_of(title);
                self.world.say(format!("Challenge: {title_text}"));
                self.world.challenges.push(Challenge {
                    id: challenge,
                    title,
                    quest,
                    success,
                    position,
                })
            }
        }
    }

    fn dispatch(
        &mut self,
        context: &mut NativeContext<'_>,
        name: &'static str,
        a: &[Value],
    ) -> Option<Vec<Value>> {
        let world = &mut self.world;
        let now = world.time;
        let task = context.task;
        Some(match name {
            // Camera.
            "SET_CAMERA_POSITION" => {
                world.camera.position = vec3(a, 0);
                world.camera.position_move = None;
                vec![]
            }
            "SET_CAMERA_FOCUS" => {
                world.camera.focus = vec3(a, 0);
                world.camera.focus_move = None;
                world.camera.follow = None;
                vec![]
            }
            "MOVE_CAMERA_POSITION" => {
                self.camera_move(false, vec3(a, 0), a[3].float());
                vec![]
            }
            "MOVE_CAMERA_FOCUS" => {
                self.world.camera.follow = None;
                self.camera_move(true, vec3(a, 0), a[3].float());
                vec![]
            }
            "SET_CAMERA_POS_FOC_LENS" => {
                world.camera.position = vec3(a, 0);
                world.camera.focus = vec3(a, 3);
                world.camera.lens = a[6].float();
                vec![]
            }
            "MOVE_CAMERA_POS_FOC_LENS" => {
                let seconds = a[7].float();
                self.camera_move(false, vec3(a, 0), seconds);
                self.camera_move(true, vec3(a, 3), seconds);
                vec![]
            }
            "GET_CAMERA_POSITION" => cells(world.camera.position),
            "GET_CAMERA_FOCUS" => cells(world.camera.focus),
            "HAS_CAMERA_ARRIVED" => boolean(world.camera.arrived()),
            "START_CAMERA_CONTROL" => {
                let free = world.camera.owner.is_none_or(|owner| owner == task);
                if free {
                    world.camera.owner = Some(task);
                }
                boolean(free)
            }
            "END_CAMERA_CONTROL" => {
                if world.camera.owner == Some(task) || world.camera.owner.is_none() {
                    world.camera.owner = None;
                    world.camera.follow = None;
                }
                vec![]
            }
            "SET_WIDESCREEN" => {
                world.camera.widescreen = a[0].truthy();
                vec![]
            }
            "WIDESCREEN_TRANSISTION_FINISHED" => boolean(true),
            // An object turns to face a point or another object.
            "SET_FOCUS" | "SET_FOCUS_ON_OBJECT" => {
                let target = if name == "SET_FOCUS" {
                    vec3(a, 1)
                } else {
                    world.position(a[1].object())
                };
                if let Some(object) = world.get_mut(a[0].object()) {
                    let offset = target - object.position;
                    if offset.x != 0.0 || offset.z != 0.0 {
                        object.angle = offset.x.atan2(offset.z);
                    }
                }
                vec![]
            }
            "SET_FOCUS_FOLLOW"
            | "SET_FOCUS_AND_POSITION_FOLLOW"
            | "FOCUS_FOLLOW"
            | "SET_POSITION_FOLLOW" => {
                world.camera.follow = Some(a[0].object()).filter(|id| *id != 0);
                vec![]
            }
            "RELEASE_OBJECT_FOCUS" => {
                world.camera.follow = None;
                vec![]
            }
            "MOVE_CAMERA_TO_FACE_OBJECT" => {
                let target = world.position(a[0].object());
                let distance = a[1].float().max(5.0);
                let seconds = a[2].float();
                let from = world.camera.position;
                let mut direction = Vec3::new(from.x - target.x, 0.0, from.z - target.z);
                if direction.length_squared() < 1.0 {
                    direction = Vec3::new(1.0, 0.0, 0.0);
                }
                let position = target + direction.normalize() * distance + Vec3::Y * distance * 0.5;
                self.camera_move(false, position, seconds);
                self.camera_move(true, target, seconds);
                vec![]
            }
            "MOVE_CAMERA_LENS" | "SET_CAMERA_LENS" => {
                world.camera.lens = a[0].float();
                vec![]
            }
            "CONVERT_CAMERA_POSITION" | "CONVERT_CAMERA_FOCUS" => {
                // Converts a stored camera enum; without the camera table use
                // the current view so cut-scenes stay where they are.
                if name == "CONVERT_CAMERA_FOCUS" {
                    cells(world.camera.focus)
                } else {
                    cells(world.camera.position)
                }
            }
            "GET_FACING_CAMERA_POSITION" => {
                let distance = a[0].float();
                let camera = &world.camera;
                let forward = (camera.focus - camera.position).normalize_or_zero();
                cells(world.ground(camera.position + forward * distance))
            }
            "RUN_CAMERA_PATH"
            | "SHAKE_CAMERA"
            | "SET_CAMERA_ZONE"
            | "STORE_CAMERA_DETAILS"
            | "RESTORE_CAMERA_DETAILS"
            | "START_DUAL_CAMERA"
            | "RELEASE_DUAL_CAMERA"
            | "UPDATE_DUAL_CAMERA"
            | "SET_FIXED_CAM_ROTATION"
            | "CAMERA_PROPERTIES"
            | "SET_CLIPPING_WINDOW"
            | "CLEAR_CLIPPING_WINDOW" => vec![],
            "GAME_THING_FIELD_OF_VIEW" | "POS_FIELD_OF_VIEW" | "GAME_THING_CAN_VIEW_CAMERA" => {
                let at = if name == "POS_FIELD_OF_VIEW" {
                    vec3(a, 0)
                } else {
                    world.position(a[0].object())
                };
                let camera = &world.camera;
                let view = (camera.focus - camera.position).normalize_or_zero();
                let to = (at - camera.position).normalize_or_zero();
                boolean(view.dot(to) > 0.6)
            }

            // Dialogue and text.
            "START_DIALOGUE" => {
                let free = world.dialogue.owner.is_none_or(|owner| owner == task);
                if free {
                    world.dialogue.owner = Some(task);
                }
                boolean(free)
            }
            "END_DIALOGUE" => {
                if world.dialogue.owner == Some(task) || world.dialogue.owner.is_none() {
                    world.dialogue.owner = None;
                    world.dialogue.line = None;
                    // The next conversation starts on a clean screen.
                    world.dialogue.history.clear();
                }
                vec![]
            }
            "GAME_CLOSE_DIALOGUE" | "GAME_CLEAR_DIALOGUE" => {
                world.dialogue.line = None;
                world.dialogue.history.clear();
                vec![]
            }
            "RUN_TEXT" | "RUN_TEXT_WITH_NUMBER" => {
                let id = a[1].int();
                let entry = self.text.get(id);
                // Help asked of an object that has none says nothing.
                world.dialogue.line = Some(Line {
                    text: id,
                    started: now,
                    read: entry.is_none(),
                    temporary: None,
                    awaits_click: a.get(2).is_some_and(|with| with.int() == 1),
                });
                if entry.is_none() {
                    return Some(vec![]);
                }
                world.dialogue.history.push(id);
                let entry = self.text.get(id);
                let (speaker, text) = entry.map_or(("?".into(), format!("<text {id}>")), |e| {
                    (e.narrator.clone(), e.text.clone())
                });
                self.world.say(format!("{speaker}: {text}"));
                vec![]
            }
            "TEMP_TEXT" | "TEMP_TEXT_WITH_NUMBER" => {
                let text = context.string(a[1]);
                world.dialogue.line = Some(Line {
                    text: -1,
                    started: now,
                    read: false,
                    temporary: Some(text.clone()),
                    awaits_click: false,
                });
                self.world.say(format!("text: {text}"));
                vec![]
            }
            "TEXT_READ" => boolean(self.line_finished()),
            "GAME_DRAW_TEXT" | "GAME_DRAW_TEMP_TEXT" => {
                // (string, left, top, width, height, letter height, fade
                // seconds)
                let id = a[0].int();
                let text = context
                    .program
                    .string_starting_at(id.max(0) as u32)
                    .or_else(|| self.text.get(id).map(|entry| entry.text.clone()))
                    .unwrap_or_default();
                let frame = [1, 2, 3, 4, 5].map(|at| a[at].float());
                world.screen_texts.push(ScreenText {
                    text: text.clone(),
                    frame,
                    started: now,
                    duration: if name == "GAME_DRAW_TEXT" { 8.0 } else { 4.0 },
                    permanent: false,
                });
                self.world.say(format!("caption: {text}"));
                vec![]
            }
            "FADE_ALL_DRAW_TEXT" => {
                world.screen_texts.clear();
                vec![]
            }
            "SET_DRAW_TEXT_COLOUR" | "GAME_PLAY_SAY_SOUND_EFFECT" => vec![],
            "SAY_SOUND_EFFECT_PLAYING" => boolean(false),
            "SPIRIT_EJECT" | "SPIRIT_APPEAR" => {
                if let Some(spirit) = world.spirits.get_mut(a[0].int().clamp(0, 2) as usize) {
                    spirit.visible = true;
                }
                vec![]
            }
            "SPIRIT_HOME" | "SPIRIT_DISAPPEAR" => {
                if let Some(spirit) = world.spirits.get_mut(a[0].int().clamp(0, 2) as usize) {
                    spirit.visible = false;
                    spirit.pointing = None;
                }
                vec![]
            }
            "SPIRIT_POINT_POS" => {
                if let Some(spirit) = world.spirits.get_mut(a[0].int().clamp(0, 2) as usize) {
                    spirit.pointing = Some(vec3(a, 1));
                }
                vec![]
            }
            "SPIRIT_POINT_GAME_THING" => {
                let at = world.position(a[1].object());
                if let Some(spirit) = world.spirits.get_mut(a[0].int().clamp(0, 2) as usize) {
                    spirit.pointing = Some(at);
                }
                vec![]
            }
            "STOP_POINTING" => {
                if let Some(spirit) = world.spirits.get_mut(a[0].int().clamp(0, 2) as usize) {
                    spirit.pointing = None;
                }
                vec![]
            }
            "IS_SPIRIT_READY" => boolean(true),
            "SPIRIT_SPEAKS" => boolean(true),
            "CLING_SPIRIT" | "FLY_SPIRIT" | "SPIRIT_PLAYED" | "LOOK_AT_POSITION"
            | "LOOK_GAME_THING" | "STOP_LOOKING" => vec![],

            // Game speed and fades.
            "START_GAME_SPEED" => {
                world.game_speed_owner = Some(task);
                vec![]
            }
            "END_GAME_SPEED" => {
                world.game_speed_owner = None;
                vec![]
            }
            "SET_FADE" => {
                let by = context.script.name.clone();
                world.say(format!("{by} fades out over {}s", a[3].float()));
                world.fade = Fade {
                    target: 1.0,
                    from: world.fade.level(now),
                    start: now,
                    duration: a[3].float(),
                    colour: [a[0].float(), a[1].float(), a[2].float()],
                };
                vec![]
            }
            "SET_FADE_IN" => {
                let by = context.script.name.clone();
                world.say(format!("{by} fades in over {}s", a[0].float()));
                world.fade = Fade {
                    target: 0.0,
                    from: world.fade.level(now),
                    start: now,
                    duration: a[0].float(),
                    colour: world.fade.colour,
                };
                vec![]
            }
            "FADE_FINISHED" => boolean(world.fade.finished(now)),
            "SET_GAMESPEED" | "SET_HIGH_GRAPHICS_DETAIL" | "SET_GRAPHICS_CLIPPING" => vec![],

            // Objects.
            "CREATE" => {
                let kind = ObjectType::from_script(a[0].int());
                let id = world.create(kind, a[1].int(), vec3(a, 2));
                object(id)
            }
            "CREATE_WITH_ANGLE_AND_SCALE" => {
                let kind = ObjectType::from_script(a[2].int());
                let id = world.create(kind, a[3].int(), vec3(a, 4));
                if let Some(object) = world.get_mut(id) {
                    object.angle = a[0].float();
                    object.scale = a[1].float();
                }
                object(id)
            }
            "CREATE_HIGHLIGHT" => {
                let id = world.create(ObjectType::Highlight, a[0].int(), vec3(a, 1));
                if let Some(object) = world.get_mut(id) {
                    object.highlight = Some(Highlight {
                        kind: a[0].int(),
                        challenge: a[4].int(),
                    });
                    object.pickupable = false;
                }
                object(id)
            }
            "CREATE_TIMER" => {
                let id = world.create(ObjectType::Timer, 0, Vec3::ZERO);
                if let Some(object) = world.get_mut(id) {
                    object.timer = Some((now, a[0].float()));
                }
                object(id)
            }
            "SET_TIMER_TIME" => {
                if let Some(object) = world.get_mut(a[0].object()) {
                    object.timer = Some((now, a[1].float()));
                }
                vec![]
            }
            "GET_TIMER_TIME_REMAINING" => {
                let remaining = world
                    .get(a[0].object())
                    .and_then(|o| o.timer)
                    .map_or(0.0, |(start, length)| {
                        (length as f64 - (now - start)).max(0.0) as f32
                    });
                float(remaining)
            }
            "GET_TIMER_TIME_SINCE_SET" => {
                let since = world
                    .get(a[0].object())
                    .and_then(|o| o.timer)
                    .map_or(0.0, |(start, _)| (now - start) as f32);
                float(since)
            }
            // (object): the help text the spirits read about an object,
            // or the first and last of a run of them. Only dispensers'
            // are known; for anything else there is none.
            "GET_HELP" | "GET_FIRST_HELP" | "GET_LAST_HELP" => {
                let dispenser = world
                    .get(a[0].object())
                    .is_some_and(|o| o.kind == ObjectType::SpellDispenser);
                let help = match name {
                    "GET_FIRST_HELP" | "GET_HELP" if dispenser => "HELP_TEXT_SPELL_DISPENSER_04",
                    "GET_LAST_HELP" if dispenser => "HELP_TEXT_SPELL_DISPENSER_06",
                    _ => "",
                };
                float(self.text.find(help).unwrap_or(-1) as f32)
            }
            "CREATE_REWARD" | "CREATE_REWARD_IN_TOWN" => {
                let at = vec3(a, if name == "CREATE_REWARD" { 1 } else { 2 });
                let id = world.create(ObjectType::Reward, a[0].int(), at);
                self.world.say(format!("reward {} appears", a[0].int()));
                object(id)
            }
            "FLOCK_CREATE" => object(world.create(ObjectType::Flock, -1, vec3(a, 0))),
            "FLOCK_ATTACH" => {
                let (member, flock) = (a[0].object(), a[1].object());
                if let Some(object) = world.get_mut(member) {
                    object.flock = Some(flock).filter(|f| *f != 0);
                }
                object(member)
            }
            "FLOCK_DETACH" => {
                let member = a[0].object();
                let member = if member == 0 {
                    world
                        .members(a[1].object())
                        .map(|o| o.id)
                        .next()
                        .unwrap_or(0)
                } else {
                    member
                };
                if let Some(object) = world.get_mut(member) {
                    object.flock = None;
                }
                object(member)
            }
            "FLOCK_DISBAND" => {
                let flock = a[0].object();
                for object in world.objects.values_mut() {
                    if object.flock == Some(flock) {
                        object.flock = None;
                    }
                }
                vec![]
            }
            "FLOCK_MEMBER" => {
                let member = world.get(a[0].object()).and_then(|o| o.flock) == Some(a[1].object());
                boolean(member)
            }
            "ID_SIZE" | "ID_ADULT_SIZE" | "ID_POISONED_SIZE" => {
                let container = a[0].object();
                let count = world.members(container).count();
                float(count as f32)
            }
            "OBJECT_ADULT_CAPACITY" => float(10.0),
            "CALL" => object(self.find(a[0].int(), a[1].int(), vec3(a, 2), 10.0, a[5].truthy())),
            "CALL_NEAR" => object(self.find(
                a[0].int(),
                a[1].int(),
                vec3(a, 2),
                a[5].float(),
                a[6].truthy(),
            )),
            // (type, position, radius, excluding scripted): no subtype.
            "CALL_FLYING" => object(self.find(
                a[0].int(),
                super::world::ANY_SUBTYPE,
                vec3(a, 1),
                a[4].float().max(10.0),
                a[5].truthy(),
            )),
            "CALL_NEAR_IN_STATE" => object(self.find(
                a[0].int(),
                a[1].int(),
                vec3(a, 3),
                a[6].float(),
                a[7].truthy(),
            )),
            "CALL_IN" | "CALL_NOT_POISONED_IN" => {
                object(self.find_in(a[0].int(), a[1].int(), a[2].object(), None, a[3].truthy()))
            }
            "CALL_IN_NEAR" => object(self.find_in(
                a[0].int(),
                a[1].int(),
                a[2].object(),
                Some((vec3(a, 3), a[6].float())),
                a[7].truthy(),
            )),
            "CALL_IN_NOT_NEAR" => {
                let (kind, subtype, container) = (
                    ObjectType::from_script(a[0].int()),
                    a[1].int(),
                    a[2].object(),
                );
                let at = vec3(a, 3);
                let radius = a[6].float();
                let id = world
                    .members(container)
                    .filter(|o| o.matches(kind, subtype))
                    .find(|o| o.flat().distance(Vec2::new(at.x, at.z)) > radius)
                    .map_or(0, |o| o.id);
                object(id)
            }
            "GET_TOWN_WITH_ID" => {
                let index = a[0].int();
                let id = world
                    .objects
                    .values()
                    .find(|o| o.kind == ObjectType::Town && o.town_index == Some(index))
                    .map_or(0, |o| o.id);
                object(id)
            }
            "GET_NEAREST_TOWN_OF_PLAYER" => {
                let (at, player, radius) = (vec3(a, 0), a[3].int(), a[4].float());
                let id = world
                    .objects
                    .values()
                    .filter(|o| o.kind == ObjectType::Town && o.player == player && o.alive)
                    .map(|o| (o.flat().distance(Vec2::new(at.x, at.z)), o.id))
                    .filter(|(d, _)| *d <= radius)
                    .min_by(|x, y| x.0.total_cmp(&y.0))
                    .map_or(0, |(_, id)| id);
                object(id)
            }
            "GET_PLAYER_TOWN_TOTAL" => {
                let player = a[0].int();
                let count = world
                    .objects
                    .values()
                    .filter(|o| o.kind == ObjectType::Town && o.alive && o.player == player)
                    .count();
                float(count as f32)
            }
            "OBJECT_DELETE" => {
                let id = a[0].object();
                if world
                    .get(id)
                    .is_some_and(|o| o.kind == ObjectType::Creature)
                {
                    let script = context.script.name.clone();
                    world.say(format!("{script} deletes creature {id}"));
                }
                world.delete(id);
                vec![]
            }
            "THING_VALID" => boolean(world.get(a[0].object()).is_some()),
            "GET_POSITION" => cells(world.position(a[0].object())),
            "SET_POSITION" => {
                let at = vec3(a, 1);
                if let Some(object) = world.get_mut(a[0].object()) {
                    object.position = at;
                    object.motion = None;
                    object.velocity = Vec3::ZERO;
                }
                vec![]
            }
            "GET_DISTANCE" => float(vec3(a, 0).distance(vec3(a, 3))),
            "GET_LAND_HEIGHT" => {
                let at = vec3(a, 0);
                float(world.height(at.x, at.z))
            }
            "GET_PROPERTY" => float(self.property(a[0].int(), a[1].object())),
            "SET_PROPERTY" => {
                self.set_property(a[0].int(), a[1].object(), a[2].float());
                vec![]
            }
            "IS_OF_TYPE" => {
                let matches = world
                    .get(a[0].object())
                    .is_some_and(|o| o.matches(ObjectType::from_script(a[1].int()), a[2].int()));
                boolean(matches)
            }
            "GAME_TYPE" => float(
                world
                    .get(a[0].object())
                    .map_or(0.0, |o| o.kind as u32 as f32),
            ),
            "GAME_SUB_TYPE" => float(world.get(a[0].object()).map_or(0.0, |o| o.subtype as f32)),
            "MOVE_GAME_THING" => {
                self.start_move(a[0].object(), vec3(a, 1), a[4].float());
                vec![]
            }
            "WALK_PATH" => {
                // The path tables are not decoded; walkers head for the
                // nearest village, which is where the campaign's paths lead.
                let id = a[0].object();
                let from = world.position(id);
                let town = world
                    .objects
                    .values()
                    .filter(|o| o.kind == ObjectType::Town && o.alive)
                    .min_by(|x, y| {
                        x.position
                            .distance(from)
                            .total_cmp(&y.position.distance(from))
                    })
                    .map(|o| o.position);
                if let Some(town) = town {
                    self.start_move(id, town, 10.0);
                }
                vec![]
            }
            "SET_HEADING_AND_SPEED" => {
                let (id, at, speed) = (a[0].object(), vec3(a, 1), a[4].float());
                self.start_move(id, at, 2.0);
                if let Some(object) = self.world.get_mut(id)
                    && let Some(motion) = &mut object.motion
                {
                    motion.speed = speed.clamp(1.0, 60.0);
                }
                vec![]
            }
            "SET_TARGET" => {
                self.start_move(a[0].object(), vec3(a, 1), 2.0);
                vec![]
            }
            "SET_SCRIPT_STATE" => {
                if let Some(object) = world.get_mut(a[0].object()) {
                    object.script_state = a[1].int();
                    object.scripted = true;
                }
                vec![]
            }
            "SET_SCRIPT_STATE_POS" => {
                let at = vec3(a, 1);
                if let Some(object) = world.get_mut(a[0].object()) {
                    object.scripted = true;
                    object.script_state = 1;
                }
                self.start_move(a[0].object(), at, 2.0);
                vec![]
            }
            "SET_SCRIPT_ULONG" | "SET_SCRIPT_FLOAT" | "OVERRIDE_STATE_ANIMATION" => {
                if let Some(object) = world.get_mut(a[0].object()) {
                    object.animation = a[1].int();
                    object.scripted = true;
                }
                vec![]
            }
            "RELEASE_FROM_SCRIPT" => {
                if let Some(object) = world.get_mut(a[0].object()) {
                    object.scripted = false;
                }
                vec![]
            }
            "SET_ID_PICKUPABLE" => {
                if let Some(object) = world.get_mut(a[1].object()) {
                    object.pickupable = a[0].truthy();
                }
                vec![]
            }
            "SET_ID_MOVEABLE" => {
                if let Some(object) = world.get_mut(a[1].object()) {
                    object.moveable = a[0].truthy();
                }
                vec![]
            }
            "SET_INDESTRUCTABLE" => {
                if let Some(object) = world.get_mut(a[1].object()) {
                    object.indestructible = a[0].truthy();
                }
                vec![]
            }
            "SET_ACTIVE" => {
                if let Some(object) = world.get_mut(a[1].object()) {
                    object.active = a[0].truthy();
                }
                vec![]
            }
            "IS_ACTIVE" => boolean(world.get(a[0].object()).is_some_and(|o| o.active)),
            "SET_OPEN_CLOSE" => {
                if let Some(object) = world.get_mut(a[1].object()) {
                    object.open = a[0].truthy();
                }
                vec![]
            }
            "SET_ON_FIRE" => {
                if let Some(object) = world.get_mut(a[1].object()) {
                    object.on_fire = a[0].truthy();
                }
                vec![]
            }
            "IS_ON_FIRE" => boolean(world.get(a[0].object()).is_some_and(|o| o.on_fire)),
            "IS_FIRE_NEAR" => {
                let at = Vec2::new(a[0].float(), a[2].float());
                let radius = a[3].float();
                boolean(
                    world
                        .objects
                        .values()
                        .any(|o| o.on_fire && o.flat().distance(at) <= radius),
                )
            }
            "SET_SKELETON" => {
                if let Some(object) = world.get_mut(a[1].object()) {
                    object.skeleton = a[0].truthy();
                }
                vec![]
            }
            "IS_SKELETON" => boolean(world.get(a[0].object()).is_some_and(|o| o.skeleton)),
            "SET_HURT_BY_FIRE"
            | "SET_SET_ON_FIRE"
            | "SET_AFFECTED_BY_WIND"
            | "SET_POISONED"
            | "SET_TEMPERATURE"
            | "SET_DRAW_HIGHLIGHT"
            | "SET_INTRO_BUILDING"
            | "SET_OBJECT_FADE_IN"
            | "SET_OBJECT_CARRYING"
            | "HIGHLIGHT_PROPERTIES"
            | "SET_SCAFFOLD_PROPERTIES"
            | "SET_ANIMATION_MODIFY"
            | "SET_DISCIPLE" => vec![],
            "IS_POISONED" => boolean(false),
            "SET_MAGIC_IN_OBJECT" => {
                if let Some(object) = world.get_mut(a[2].object()) {
                    object.magic = if a[0].truthy() { a[1].int() } else { 0 };
                }
                vec![]
            }
            "GET_OBJECT_STATE" => float(
                world
                    .get(a[0].object())
                    .map_or(0.0, |o| o.script_state as f32),
            ),
            "GAME_THING_CLICKED" => {
                let id = a[0].object();
                let clicked = id != 0 && world.input.clicked == Some(id);
                boolean(clicked)
            }
            "CLEAR_CLICKED_OBJECT" => {
                world.input.clicked = None;
                vec![]
            }
            "GET_OBJECT_CLICKED" => object(world.input.clicked.unwrap_or(0)),
            "GAME_THING_HIT" => {
                let hit = world.get(a[0].object()).is_some_and(|o| o.hit);
                boolean(hit)
            }
            "CLEAR_HIT_OBJECT" => {
                for object in world.objects.values_mut() {
                    object.hit = false;
                }
                vec![]
            }
            "GET_OBJECT_WHICH_HIT" | "GET_HIT_OBJECT" => object(0),
            "GET_TIME_SINCE_OBJECT_ATTACKED" => float(1.0e6),
            "SPECIAL_EFFECT_POSITION" => {
                let at = vec3(a, 1);
                let id = world.create(ObjectType::Marker, -1, at);
                if let Some(file) = effects::spot_visual(a[0].int()) {
                    world.start_effect(file, at, None, Some(id), a[4].float());
                }
                object(id)
            }
            "SPECIAL_EFFECT_OBJECT" => {
                let target = a[1].object();
                let id = world.create(ObjectType::Marker, -1, world.position(target));
                if let Some(file) = effects::spot_visual(a[0].int()) {
                    let at = world.position(target);
                    world.start_effect(file, at, Some(target), Some(id), a[2].float());
                }
                object(id)
            }
            "PLAYED" => boolean(true),
            "PLAYED_PERCENTAGE" => float(1.0),
            "INFLUENCE_POSITION" | "INFLUENCE_OBJECT" => {
                object(world.create(ObjectType::InfluenceRing, -1, Vec3::ZERO))
            }
            "SET_VIRTUAL_INFLUENCE" => vec![],
            "GET_INFLUENCE" => float(1.0),
            "BUILD_BUILDING" => {
                let at = vec3(a, 0);
                let flat = Vec2::new(at.x, at.z);
                if let Some(object) = world
                    .objects
                    .values_mut()
                    .filter(|o| matches!(o.kind, ObjectType::Abode | ObjectType::Citadel))
                    .min_by(|x, y| x.flat().distance(flat).total_cmp(&y.flat().distance(flat)))
                {
                    object.built = 1.0;
                }
                vec![]
            }
            "POPULATE_CONTAINER" => {
                let (container, count, kind, subtype) =
                    (a[0].object(), a[1].int(), a[2].int(), a[3].int());
                let at = world.position(container);
                for i in 0..count.clamp(0, 50) {
                    let angle = i as f32 * 2.4;
                    let id = world.create(
                        ObjectType::from_script(kind),
                        subtype,
                        at + Vec3::new(angle.cos() * 6.0, 0.0, angle.sin() * 6.0),
                    );
                    if let Some(object) = world.get_mut(id) {
                        object.town = Some(container);
                    }
                }
                vec![]
            }
            "BELIEF_FOR_PLAYER" => {
                let (id, player) = (a[0].object(), a[1].int().clamp(0, 7) as usize);
                float(world.get(id).map_or(0.0, |o| o.belief[player]))
            }
            "SET_PLAYER_BELIEF" => {
                let (id, player, value) =
                    (a[0].object(), a[1].int().clamp(0, 7) as usize, a[2].float());
                if let Some(object) = world.get_mut(id) {
                    object.belief[player] = value;
                }
                vec![]
            }
            "OBJECT_RELATIVE_BELIEF" => float(0.5),
            "GET_RESOURCE" => float(
                world
                    .get(a[1].object())
                    .map_or(0.0, |o| o.resources[a[0].int().clamp(0, 2) as usize]),
            ),
            "ADD_RESOURCE" | "REMOVE_RESOURCE" => {
                let (kind, amount, id) =
                    (a[0].int().clamp(0, 2) as usize, a[1].float(), a[2].object());
                let sign = if name == "ADD_RESOURCE" { 1.0 } else { -1.0 };
                let removed = world.get_mut(id).map_or(0.0, |o| {
                    let before = o.resources[kind];
                    o.resources[kind] = (before + sign * amount).max(0.0);
                    (before - o.resources[kind]).abs()
                });
                float(removed)
            }
            "GET_TOWN_AND_VILLAGER_HEALTH_TOTAL" => float(100.0),
            "GET_TOWN_WORSHIP_DEATHS" | "GET_SACRIFICE_TOTAL" => float(0.0),
            "SET_TOWN_DESIRE_BOOST"
            | "SET_CAN_BUILD_WORSHIPSITE"
            | "SET_MAGIC_PROPERTIES"
            | "SET_MAGIC_RADIUS" => vec![],
            "OBJECT_INFO_BITS" => float(world.info_bits(a[0].object())),
            "INSIDE_TEMPLE" => boolean(world.inside_temple.is_some()),
            "GET_TOTAL_EVENTS" => float(world.events.get(&a[0].int()).copied().unwrap_or(0.0)),
            "GET_ACTION_COUNT" => float(world.action_count(a[1].object(), a[0].int()) as f32),
            "GET_DEAD_LIVING" => object(0),
            "SEX_IS_MALE" => boolean(true),
            "CREATE_RANDOM_VILLAGER_OF_TRIBE" => {
                let id = world.create(ObjectType::Villager, -1, vec3(a, 1));
                object(id)
            }
            "GET_FIRST_IN_CONTAINER" => object(
                world
                    .members(a[0].object())
                    .map(|o| o.id)
                    .next()
                    .unwrap_or(0),
            ),
            "GET_NEXT_IN_CONTAINER" => {
                let after = a[1].object();
                let id = world
                    .members(a[0].object())
                    .map(|o| o.id)
                    .skip_while(|id| *id != after)
                    .nth(1)
                    .unwrap_or(0);
                object(id)
            }
            "GET_TARGET_RELATIVE_POS" => {
                let (from, to, distance) = (vec3(a, 2), vec3(a, 5), a[0].float());
                let direction = (to - from).normalize_or_zero();
                cells(world.ground(to + direction * distance))
            }
            "GET_ARSE_POSITION" => cells(world.position(a[0].object())),
            "GET_HAND_POSITION" => cells(world.hand.position),
            "GET_OBJECT_HELD" => object(if a.is_empty() {
                world.hand.held.unwrap_or(0)
            } else {
                0
            }),
            "GET_HAND_STATE" => float(world.hand.held.is_some() as u8 as f32),
            "IS_LOCKED_INTERACTION" => boolean(world.is_held_interaction(a[0].object())),
            "SET_INTERFACE_INTERACTION"
            | "SET_INTERFACE_CITADEL"
            | "ENABLE_DISABLE_MUSIC"
            | "SET_HELP_SYSTEM"
            | "SET_LEASH_WORKS"
            | "SET_DRAW_LEASH"
            | "SET_HAND_DEMO_KEYS" => {
                if name == "SET_INTERFACE_INTERACTION" {
                    world.interaction = a[0].int();
                }
                vec![]
            }
            "KEY_DOWN" => boolean(world.input.keys.contains(&a[0].int())),
            "HAS_MOUSE_WHEEL" => boolean(true),
            "NUM_MOUSE_BUTTONS" => float(3.0),
            // Scripts wait on this right after starting a demonstration, so
            // it reports whether the demonstration has finished.
            "IS_PLAYING_HAND_DEMO" => boolean(world.hand_demo.is_none()),
            "HAND_DEMO_TRIGGER" => {
                boolean(world.hand_demo.as_mut().is_none_or(HandDemo::take_mark))
            }
            "PLAY_HAND_DEMO" => {
                let name = context.string(a[0]);
                world.hand_demo = self
                    .install
                    .as_ref()
                    .and_then(|install| {
                        Recording::read(install, &name)
                            .inspect_err(|error| eprintln!("No hand demonstration: {error}"))
                            .ok()
                    })
                    .map(|recording| HandDemo::new(recording, a[1].truthy()));
                self.world.say(format!("hand demonstration {name}"));
                vec![]
            }
            // The game plays a movie and comes back to the land afterwards,
            // whatever the fade was.
            "SET_AVI_SEQUENCE" => {
                if a[0].truthy() {
                    world.movie = Some((a[1].int(), now));
                    world.fade = Fade::default();
                    world.say(format!("movie {}", a[1].int()));
                }
                vec![]
            }
            "PLAY_GESTURE" | "PLAY_JC_SPECIAL" | "THING_JC_SPECIAL" | "START_IMMERSION"
            | "STOP_IMMERSION" => vec![],
            "IMMERSION_EXISTS" => boolean(false),

            // Timekeeping and randomness.
            "RANDOM" => {
                let (lo, hi) = (a[0].float(), a[1].float());
                float(lo + (hi - lo) * self.random())
            }
            "RANDOM_ULONG" => {
                let (lo, hi) = (a[0].int(), a[1].int());
                let value = lo + ((hi - lo + 1).max(1) as f32 * self.random()) as i32;
                float(value.min(hi) as f32)
            }
            "DLL_GETTIME" => float(world.time as f32),
            "GET_GAME_TIME" => float(world.game_hour),
            "SET_GAME_TIME" => {
                world.game_hour = a[0].float();
                vec![]
            }
            "MOVE_GAME_TIME" => {
                world.game_hour = a[0].float();
                vec![]
            }
            "GAME_TIME_ON_OFF" => {
                world.game_time_running = a[0].truthy();
                vec![]
            }
            "GET_REAL_TIME" | "GET_REAL_DAY" | "GET_REAL_WEEKDAY" | "GET_REAL_MONTH"
            | "GET_REAL_YEAR" => float(1.0),
            "GET_EVENTS_PER_SECOND" | "GET_TIME_SINCE" => float(0.0),

            // Magic and spells.
            "HAS_PLAYER_MAGIC" => {
                let (magic, player) = (a[0].int(), a[1].int());
                boolean(world.player_magic.contains(&(player, magic)))
            }
            "SET_PLAYER_MAGIC" => {
                let entry = (a[2].int(), a[0].int());
                if a[1].truthy() {
                    if !world.player_magic.contains(&entry) {
                        world.player_magic.push(entry);
                    }
                } else {
                    world.player_magic.retain(|e| *e != entry);
                }
                vec![]
            }
            "GAME_SET_MANA" => {
                if let Some(object) = world.get_mut(a[0].object()) {
                    object.properties.insert(1000, a[1].float());
                }
                vec![]
            }
            "GET_MANA" => float(
                world
                    .get(a[0].object())
                    .and_then(|o| o.properties.get(&1000).copied())
                    .unwrap_or(0.0),
            ),
            "GET_MANA_FOR_SPELL" => float(0.0),
            "SPELL_AT_POS" | "SPELL_AT_POINT" | "SPELL_AT_THING" => {
                // The effect of a spell a script casts, not one to take.
                let (at, follow, from, radius, seconds) = match name {
                    "SPELL_AT_POS" => {
                        let from = Some(vec3(a, 4));
                        (vec3(a, 1), None, from, a[7].float(), a[8].float())
                    }
                    "SPELL_AT_POINT" => (vec3(a, 1), None, None, 0.0, 0.0),
                    _ => {
                        let target = a[1].object();
                        let (at, from) = (world.position(target), Some(vec3(a, 2)));
                        (at, Some(target), from, a[5].float(), a[6].float())
                    }
                };
                let id = world.create(ObjectType::OneShotSpell, -1, at);
                if let Some(file) = effects::magic(a[0].int()) {
                    world.start_effect(file, at, follow, Some(id), seconds);
                    world.set_effect_magnitude(radius);
                    // Casting from the spot itself is no cast from afar.
                    if let Some(from) = from.filter(|from| from.distance(at) > 1.0) {
                        world.cast_effect_from(from);
                    }
                }
                if let Some(spell) = world.get_mut(id) {
                    spell.pickupable = false;
                }
                object(id)
            }
            "PLAYER_SPELL_CAST_TIME" | "PLAYER_SPELL_LAST_CAST" => float(0.0),
            "GET_LAST_SPELL_CAST_POS" => cells(Vec3::ZERO),
            "IS_AFFECTED_BY_SPELL" | "IS_WIND_MAGIC_AT_POS" => boolean(false),
            "KILL_STORMS_IN_AREA" | "CLEAR_PLAYER_SPELL_CHARGING" | "GET_SPELL_ICON_IN_TEMPLE" => {
                vec![]
            }

            // Land and campaign flow.
            "LOAD_MAP" => {
                let path = context.string(a[0]);
                self.world.say(format!("load map {path}"));
                match self.install.clone() {
                    Some(install) => {
                        match super::runner::enter_land(&install, &mut self.world, &path) {
                            Ok(name) => self.entered.push(name),
                            Err(error) => self.world.say(format!("load map {path}: {error}")),
                        }
                    }
                    None => self.world.pending_land = Some(path),
                }
                vec![]
            }
            "STOP_ALL_SCRIPTS_IN_FILES_EXCLUDING" | "STOP_SCRIPTS_IN_FILES_EXCLUDING" => {
                let files = context.string(a[0]);
                context.requests.push(Request::StopFiles {
                    files: files.split_whitespace().map(str::to_owned).collect(),
                    excluding: true,
                });
                vec![]
            }
            "STOP_SCRIPTS_IN_FILES" => {
                let files = context.string(a[0]);
                context.requests.push(Request::StopFiles {
                    files: files.split_whitespace().map(str::to_owned).collect(),
                    excluding: false,
                });
                vec![]
            }
            "STOP_SCRIPT" => {
                context
                    .requests
                    .push(Request::StopScript(context.string(a[0])));
                vec![]
            }
            "SNAPSHOT" => {
                self.snapshot(a, 11);
                vec![]
            }
            "UPDATE_SNAPSHOT" => {
                self.snapshot(a, 4);
                vec![]
            }
            "UPDATE_SNAPSHOT_PICTURE" | "MAP_SCRIPT_FUNCTION" | "SET_LAND_BALANCE" => vec![],
            "CAN_SKIP_TUTORIAL"
            | "CAN_SKIP_CREATURE_TRAINING"
            | "IS_KEEPING_OLD_CREATURE"
            | "CURRENT_PROFILE_HAS_CREATURE" => boolean(false),

            // Presentation with no effect on play.
            "START_MUSIC"
            | "STOP_MUSIC"
            | "ATTACH_MUSIC"
            | "DETACH_MUSIC"
            | "RESTART_MUSIC"
            | "SET_MUSIC_PLAY_POSITION"
            | "ENABLE_DISABLE_ALIGNMENT_MUSIC"
            | "PLAY_SOUND_EFFECT"
            | "STOP_SOUND_EFFECT"
            | "ATTACH_SOUND_TAG"
            | "DETACH_SOUND_TAG"
            | "START_ANGLE_SOUND"
            | "SET_GAME_SOUND"
            | "SET_CREATURE_SOUND"
            | "CHANGE_INNER_OUTER_PROPERTIES"
            | "CHANGE_LIGHTNING_PROPERTIES"
            | "CHANGE_TIME_FADE_PROPERTIES"
            | "CHANGE_WEATHER_PROPERTIES"
            | "CHANGE_CLOUD_PROPERTIES"
            | "PAUSE_UNPAUSE_CLIMATE_SYSTEM"
            | "PAUSE_UNPAUSE_STORM_CREATION_IN_AREA"
            | "CREATE_MIST"
            | "SET_MIST_FADE"
            | "VORTEX_PARAMETERS"
            | "ADD_SPOT_VISUAL_TARGET_POS"
            | "ADD_SPOT_VISUAL_TARGET_OBJECT"
            | "SET_HELP_SYSTEM_ON"
            | "HELP_SYSTEM_ON"
            | "DEV_FUNCTION"
            | "CREATE_REACTION"
            | "REMOVE_REACTION_OF_TYPE"
            | "DANCE_CREATE"
            | "SET_DIE_ROLL_CHECK" => {
                if name == "START_MUSIC" {
                    self.world.music = Some(a[0].int());
                } else if name == "STOP_MUSIC" {
                    self.world.music = None;
                }
                vec![]
            }
            "GAME_SOUND_PLAYING" | "MUSIC_PLAYED" => boolean(false),
            "LAST_MUSIC_LINE" => boolean(true),
            "GET_MUSIC_ENUM_DISTANCE" | "GET_MUSIC_OBJ_DISTANCE" => float(1.0e6),
            "VORTEX_FADE_OUT" => vec![],
            "FADE_OUT_VORTEX" => vec![],

            // Computer players.
            "COMPUTER_PLAYER_READY" => boolean(true),
            "SET_COMPUTER_PLAYER_POSITION"
            | "MOVE_COMPUTER_PLAYER_POSITION"
            | "ENABLE_DISABLE_COMPUTER_PLAYER"
            | "SET_COMPUTER_PLAYER_PERSONALITY"
            | "SET_COMPUTER_PLAYER_SUPPRESSION"
            | "SET_COMPUTER_PLAYER_SPEED"
            | "FORCE_COMPUTER_PLAYER_ACTION"
            | "QUEUE_COMPUTER_PLAYER_ACTION"
            | "RELEASE_COMPUTER_PLAYER"
            | "SET_COMPUTER_PLAYER_ATTITUDE"
            | "GAME_CLEAR_COMPUTER_PLAYER_ACTIONS"
            | "LOAD_COMPUTER_PLAYER_PERSONALITY"
            | "SAVE_COMPUTER_PLAYER_PERSONALITY"
            | "SET_PLAYER_ALLY"
            | "CALL_COMPUTER_PLAYER" => vec![],
            "GET_COMPUTER_PLAYER_POSITION" => cells(world.camera.focus),
            "GET_COMPUTER_PLAYER_ATTITUDE" => float(0.0),
            "GET_ALIGNMENT" => float(self.world.alignment),
            "SET_TOWN_BELIEF" => vec![],

            _ => return None,
        })
    }
}

impl Host for CampaignHost {
    fn call(
        &mut self,
        context: &mut NativeContext<'_>,
        index: usize,
        args: &[Value],
    ) -> Vec<Value> {
        let name = NATIVES[index].name;
        if self.record_polls {
            self.polls
                .entry(context.task)
                .or_default()
                .push((index, args.to_vec()));
        }
        if let Some(result) = super::creature::call(self, context, name, args) {
            return result;
        }
        match self.dispatch(context, name, args) {
            Some(result) => result,
            None => {
                *self.unimplemented.entry(name).or_default() += 1;
                Vec::new()
            }
        }
    }
}

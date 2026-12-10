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

#[derive(Default)]
pub struct Autoplayer {
    /// Seconds a line stays up before the player dismisses it.
    pub reading_delay: f64,
    pub actions: Vec<String>,
    last_click: Option<(u32, f64)>,
    /// Objects the player put down and when, so it does not pick them
    /// straight back up.
    put_down: Vec<(u32, f64)>,
    last_throw: f64,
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
}

impl Autoplayer {
    pub fn new() -> Self {
        Self {
            reading_delay: 0.3,
            ..Self::default()
        }
    }

    /// Chooses actions from the calls waiting scripts made last tick.
    pub fn decide(&mut self, host: &CampaignHost, focus: &[TaskId]) -> Vec<Action> {
        let world = &host.world;
        let now = world.time;
        let mut actions = Vec::new();
        if let Some(line) = &world.dialogue.line
            && !line.read
            && now - line.started >= self.reading_delay
        {
            actions.push(Action::ReadLine);
        }
        let camera_free = world.camera.owner.is_none();
        let camera = world.camera.position;
        let held = world.hand.held.map(|id| world.position(id));
        let mut carry: Option<Vec3> = None;
        let mut fly: Option<Vec3> = None;
        let mut double_click = false;
        let calls = focus
            .iter()
            .rev()
            .find_map(|task| host.polls.get(task).filter(|calls| !calls.is_empty()));
        if let Some(calls) = calls {
            for (index, args) in calls {
                let name = NATIVES[*index].name;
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
                            && fly.is_none()
                        {
                            fly = Some(target);
                        }
                        // Carry what the hand holds to where a script wants it.
                        if let Some(held) = held
                            && carry.is_none()
                        {
                            if a.distance(held) < 0.01 && b != Vec3::ZERO {
                                carry = Some(b);
                            } else if b.distance(held) < 0.01 && a != Vec3::ZERO {
                                carry = Some(a);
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
                    "INSIDE_TEMPLE" => match world.inside_temple {
                        None => actions.push(Action::EnterTemple),
                        Some(since) if now - since > 8.0 => actions.push(Action::LeaveTemple),
                        Some(_) => {}
                    },
                    "GAME_THING_CLICKED" => {
                        let id = args[0].object();
                        let recent = self
                            .last_click
                            .is_some_and(|(last, at)| last == id && now - at < 1.0);
                        if id != 0 && world.get(id).is_some() && !recent {
                            actions.push(Action::Click(id));
                        }
                    }
                    "GET_PROPERTY" if args[0].int() == property::IN_HAND => {
                        let id = args[1].object();
                        let recently_put_down = self
                            .put_down
                            .iter()
                            .any(|(put, at)| *put == id && now - at < 60.0);
                        if world.hand.held != Some(id)
                            && !recently_put_down
                            && world
                                .get(id)
                                .is_some_and(|o| o.pickupable && o.kind != ObjectType::Creature)
                        {
                            actions.push(Action::PickUp(id));
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some(target) = carry {
            actions.push(Action::Drop(target));
        }
        if actions.is_empty() && fly.is_none() && carry.is_none() && now - self.last_throw > 1.5 {
            // With nothing else to do, win over towns the scripts watch.
            let watched = host
                .polls
                .values()
                .flatten()
                .filter(|(index, args)| {
                    NATIVES[*index].name == "GET_PROPERTY" && args[0].int() == property::PLAYER
                })
                .map(|(_, args)| args[1].object())
                .filter(|id| {
                    world.get(*id).is_some_and(|town| {
                        town.kind == ObjectType::Town && town.player != PLAYER as i32
                    })
                })
                .min_by(|a, b| {
                    let distance = |id: &u32| world.position(*id).distance(world.camera.focus);
                    distance(a).total_cmp(&distance(b))
                });
            if let Some(town) = watched {
                actions.push(Action::Impress(town));
            }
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
                    host.world.input.clicked = Some(*id);
                    self.last_click = Some((*id, now));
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
                        }
                        self.note(&id.map(|id| format!("drop {id} at {at}")));
                    }
                }
                Action::Throw(velocity) => host.world.throw_held(*velocity),
                Action::Rotate(degrees) => host.world.rotate_camera(*degrees),
                Action::Pitch(degrees) => host.world.pitch_camera(*degrees),
                Action::Zoom(distance) => host.world.zoom_camera(*distance),
                Action::Impress(town) => {
                    self.last_throw = now;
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

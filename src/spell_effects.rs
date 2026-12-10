//! Miracle and special effects from `Data/Spells/ZSpellFiles`.
//!
//! Each `SF_*_txt.zzz` file describes a particle system as a list of
//! classes. Atoms (particles) live in numbered collections. Rules name the
//! collection they act on with `Group`: creation rules and emitters put atoms
//! into a collection, update rules move, fade and scale them, and removal
//! rules end them. An atom made with `NextGroups` gets child collections
//! that follow it. This module reads the files and runs the subset of rules
//! the campaign's effects lean on; rules it does not know are skipped.

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Arc,
};

use bevy::math::{Vec2, Vec3};
use flate2::read::ZlibDecoder;

/// A property value from an effect file.
#[derive(Clone, Debug, PartialEq)]
enum Prop {
    Number(f32),
    Text(String),
    List(Vec<i32>),
}

#[derive(Clone, Debug)]
struct Class {
    kind: String,
    name: String,
    props: HashMap<String, Prop>,
}

impl Class {
    fn number(&self, name: &str, default: f32) -> f32 {
        match self.props.get(name) {
            Some(Prop::Number(value)) => *value,
            _ => default,
        }
    }

    fn flag(&self, name: &str) -> bool {
        self.number(name, 0.0) != 0.0
    }

    fn text(&self, name: &str) -> Option<&str> {
        match self.props.get(name) {
            Some(Prop::Text(text)) => Some(text),
            _ => None,
        }
    }

    fn list(&self, name: &str) -> &[i32] {
        match self.props.get(name) {
            Some(Prop::List(list)) => list,
            _ => &[],
        }
    }

    fn group(&self) -> usize {
        self.number("Group", 0.0).max(0.0) as usize
    }
}

/// The parsed contents of one effect file.
#[derive(Debug)]
struct EffectFile {
    initially_created: Vec<usize>,
    max_age: f32,
    /// Whether it vanishes at once when closed down.
    delete_on_close: bool,
    classes: Vec<Class>,
}

fn parse_prop(kind: &str, rest: &str) -> Option<Prop> {
    let rest = rest.trim();
    match kind {
        "BOOL" | "INTEGER" | "FLOAT" => rest.parse().ok().map(Prop::Number),
        "STRING" | "PERSIS_PNTR" | "ENUM" => {
            (rest != "NULL_STRING" && !rest.is_empty()).then(|| Prop::Text(rest.to_owned()))
        }
        "ARRAY" => {
            let mut words = rest.split_whitespace();
            (words.next() == Some("SIZE")).then_some(())?;
            let size: usize = words.next()?.parse().ok()?;
            Some(Prop::List(
                words.take(size).filter_map(|w| w.parse().ok()).collect(),
            ))
        }
        _ => None,
    }
}

fn parse_effect(text: &str) -> EffectFile {
    let mut header = HashMap::new();
    let mut classes = Vec::new();
    let mut current: Option<Class> = None;
    for line in text.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("BEGINCLASS ") {
            let mut words = rest.split_whitespace();
            current = Some(Class {
                kind: words.next().unwrap_or_default().to_owned(),
                name: words.next().unwrap_or_default().to_owned(),
                props: HashMap::new(),
            });
        } else if line == "ENDCLASS" {
            classes.extend(current.take());
        } else if let Some(rest) = line.strip_prefix("PROPERTY ") {
            let mut parts = rest.splitn(3, ' ');
            let (Some(name), Some(kind)) = (parts.next(), parts.next()) else {
                continue;
            };
            let Some(value) = parse_prop(kind, parts.next().unwrap_or_default()) else {
                continue;
            };
            match &mut current {
                Some(class) => {
                    class.props.insert(name.to_owned(), value);
                }
                None => {
                    header.insert(name.to_owned(), value);
                }
            }
        }
    }
    let initially_created = match header.get("InitiallyCreated") {
        Some(Prop::List(list)) => list
            .iter()
            .enumerate()
            .filter(|(_, created)| **created != 0)
            .map(|(group, _)| group)
            .collect(),
        _ => vec![0],
    };
    let max_age = match header.get("MaxSpellAge") {
        Some(Prop::Number(age)) => *age,
        _ => -1.0,
    };
    EffectFile {
        initially_created,
        max_age,
        delete_on_close: matches!(
            header.get("DeleteOnCloseDown"),
            Some(Prop::Number(flag)) if *flag != 0.0
        ),
        classes,
    }
}

/// Inflates a `.zzz` file: the uncompressed size, then a zlib stream.
fn unpack(bytes: &[u8]) -> io::Result<Vec<u8>> {
    let size = bytes
        .get(..4)
        .map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "short effect file"))?;
    let mut out = Vec::with_capacity(size);
    ZlibDecoder::new(&bytes[4..])
        .take(size as u64 + 1)
        .read_to_end(&mut out)?;
    if out.len() != size {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "effect file size mismatch",
        ));
    }
    Ok(out)
}

/// Finds `relative` under `root`, ignoring case in every component, as the
/// original game's paths do.
pub fn find_file(root: &Path, relative: &str) -> Option<PathBuf> {
    let mut path = root.to_owned();
    for part in relative
        .split(['\\', '/'])
        .filter(|p| !p.is_empty() && *p != ".")
    {
        let exact = path.join(part);
        path = if exact.exists() {
            exact
        } else {
            fs::read_dir(&path)
                .ok()?
                .filter_map(Result::ok)
                .map(|entry| entry.path())
                .find(|candidate| {
                    candidate
                        .file_name()
                        .and_then(|name| name.to_str())
                        .is_some_and(|name| name.eq_ignore_ascii_case(part))
                })?
        };
    }
    Some(path)
}

/// How a float provider turns the spell's magnitude into a value.
#[derive(Clone, Copy, Debug)]
enum FloatSource {
    Const(f32),
    Magnitude { scale: f32, min: f32, max: f32 },
}

impl FloatSource {
    fn value(self, magnitude: f32) -> f32 {
        match self {
            Self::Const(value) => value,
            Self::Magnitude { scale, min, max } => (magnitude * scale).clamp(min, max),
        }
    }
}

/// What an atom looks like.
#[derive(Clone, Debug)]
pub enum Look {
    /// A cloud of soft puffs, `pitch` atom sizes across and `ratio` times
    /// as wide as it is high.
    Mist { pitch: f32, ratio: f32 },
    /// A camera-facing sprite from a sheet of 8 × 8 frames.
    Sprite {
        texture: String,
        first: u32,
        frames: u32,
        per_row: u32,
        rate: f32,
        looping: bool,
        random_start: bool,
        additive: bool,
        stretch: f32,
        /// Drawn up from its position rather than around it.
        on_base: bool,
        /// Kept upright, however the camera tilts.
        upright: bool,
    },
    /// A model, named in `Data/AllMeshes.h` or by file.
    Mesh {
        name: String,
        /// Added as light rather than laid over what is behind.
        additive: bool,
        /// How fast its texture slides, in textures per second.
        slide: Vec2,
    },
    /// A ribbon through a line of points, its texture one frame of a
    /// sheet repeated `tiles` times along it.
    Chain {
        texture: String,
        /// The width and height of one frame, in sheet widths.
        frame: Vec2,
        tiles: f32,
        additive: bool,
    },
    /// A glow laid on the land.
    LightMap { texture: String, pitch: u32 },
    /// Nothing drawn.
    None,
}

#[derive(Clone, Debug)]
struct Creator {
    look: Look,
    color: [f32; 4],
    scale: f32,
}

fn creator(class: &Class) -> Creator {
    let color = [
        class.number("ColorR", 255.0) / 255.0,
        class.number("ColorG", 255.0) / 255.0,
        class.number("ColorB", 255.0) / 255.0,
        class.number("ColorA", 255.0) / 255.0,
    ];
    let texture = class.text("TextureFileName").map(str::to_owned);
    let look = match class.kind.as_str() {
        "ParticleSpriteCreator" | "ParticleSymbolSpriteCreator" => match texture {
            Some(texture) => Look::Sprite {
                texture,
                first: class.number("FileOffset", 0.0) as u32,
                frames: class.number("NumFrames", 1.0).max(1.0) as u32,
                per_row: class.number("NumSpritesPerRow", 8.0).max(1.0) as u32,
                rate: class.number("FrameRate", 0.0),
                looping: class.flag("LoopAnim"),
                random_start: class.flag("RandomiseInitFrame"),
                additive: class.flag("UseAdditiveAlpha"),
                stretch: class.number("StretchVertically", 1.0),
                on_base: class.flag("CentreAtBase"),
                upright: class.flag("SetVertical"),
            },
            None => Look::None,
        },
        "ParticleMeshCreator" | "ParticleMeshCreatorAnimTextured" => {
            match class
                .text("MeshEnum")
                .filter(|name| *name != "MSH_INVALID")
                .or(class.text("MeshFileName"))
            {
                Some(name) => {
                    let rate = class.number("FrameRate", 0.0) / 10.0;
                    let slides = |axis| if class.flag(axis) { rate } else { 0.0 };
                    Look::Mesh {
                        name: name.to_owned(),
                        additive: class.flag("UseAdditiveAlpha"),
                        slide: Vec2::new(slides("SlideU"), slides("SlideV")),
                    }
                }
                None => Look::None,
            }
        }
        "ParticleChainCreator" => match texture {
            Some(texture) => Look::Chain {
                texture,
                // Lightning's files leave the frame's size out.
                frame: Vec2::new(
                    class.number("FrameWidth", 32.0),
                    class.number("FrameHeight", 64.0),
                ) / CHAIN_SHEET,
                tiles: class.number("NumTexturesForWholeChain", 1.0).max(1.0),
                additive: class.flag("UseAdditiveAlpha"),
            },
            None => Look::None,
        },
        "ParticleLightMapCreator" => match texture {
            Some(texture) => Look::LightMap {
                texture,
                pitch: class.number("Pitch", 1.0).max(1.0) as u32,
            },
            None => Look::None,
        },
        "ParticleMistCreator" => Look::Mist {
            pitch: class.number("Pitch", 12.0),
            ratio: class.number("Ratio", 2.0).max(0.1),
        },
        _ => Look::None,
    };
    Creator {
        look,
        color,
        scale: class.number("InitialScale", 1.0),
    }
}

/// What a rule's condition tests.
#[derive(Clone, Copy, Debug)]
enum Test {
    Always,
    Never,
    ClosedDown,
    CollectionBetween(f32, f32),
    CollectionAfter(f32),
}

/// When a rule applies: its test, possibly inverted.
#[derive(Clone, Copy, Debug)]
struct Condition {
    test: Test,
    invert: bool,
}

impl Condition {
    const ALWAYS: Self = Self {
        test: Test::Always,
        invert: false,
    };
    const NEVER: Self = Self {
        test: Test::Never,
        invert: false,
    };
}

#[derive(Clone, Copy, Debug)]
enum Emission {
    /// From the parent, with an optional speed.
    Point,
    /// In a cone around up, `spread` wide.
    Cone { spread: f32, radius: f32 },
    /// On a disk of `radius` around the parent.
    Disk { radius: f32, height: f32 },
    /// On a disk whose radius grows over time.
    SpreadingDisk {
        from: f32,
        to: f32,
        t0: f32,
        t1: f32,
    },
    /// Drifting at a wandering speed; the atoms die at `die_age`.
    Wisp { die_age: f32 },
}

#[derive(Clone, Debug)]
enum Rule {
    /// A storm's clouds, drawing in over its target and then striking.
    Clouds {
        count: usize,
        creator: usize,
        radius: FloatSource,
        height: FloatSource,
        scale: FloatSource,
        shade: f32,
        alpha: f32,
        form: f32,
        spin: f32,
        /// The group that holds its lightning, and when that starts.
        strikes: usize,
        delay: f32,
        life: f32,
    },
    Create {
        offset: Vec3,
        creator: usize,
        next: Vec<usize>,
        scale: Option<FloatSource>,
    },
    Sphere {
        count: usize,
        radius: f32,
        creator: usize,
        next: Vec<usize>,
    },
    Explode {
        count: usize,
        speed: (f32, f32),
        hemisphere: bool,
        creator: usize,
        next: Vec<usize>,
    },
    Emit {
        how: Emission,
        rate: f32,
        max_alive: i32,
        max_total: i32,
        speed: f32,
        creator: usize,
        next: Vec<usize>,
        /// Only once the parent is down, as flames where a fireball lands.
        landed: bool,
    },
    /// Atoms circling the edge of the spell's reach, over the land.
    Ring {
        count: usize,
        creator: usize,
        next: Vec<usize>,
    },
    /// Sparkles that flare up and die on the target, `max` at a time.
    Glints {
        creator: usize,
        /// Bursts fly off at this speed; glints stay put.
        burst: Option<f32>,
        max: usize,
        peak: f32,
        life: f32,
        alpha: f32,
    },
    Gravity {
        gravity: f32,
        max_speed: f32,
        damping: f32,
        floor: bool,
        /// How fast the ground slows what slides on it.
        drag: f32,
    },
    ChangeScale {
        from: f32,
        to: f32,
        t0: f32,
        t1: f32,
    },
    FadeAlpha {
        from: f32,
        to: f32,
        t0: f32,
        t1: f32,
    },
    FadeCollection {
        from: f32,
        to: f32,
        t0: f32,
        t1: f32,
        after_close: bool,
    },
    FadeOnCondition {
        seconds: f32,
        /// Whether the atoms grow faint, shrink, or both.
        alpha: bool,
        shrink: bool,
    },
    RemoveOld {
        age: f32,
    },
    RemoveAfterClose {
        delay: f32,
    },
    Follow,
    /// Throws an atom from where the spell is cast at its target.
    Throw {
        creator: usize,
        next: Vec<usize>,
    },
    /// Atoms strung out behind the parent as it moves.
    Trail {
        creator: usize,
        atoms: usize,
        length: f32,
        tail_scale: f32,
    },
    /// Forked lightning from the caster to places around the target.
    Bolts {
        creator: usize,
        reach: f32,
        count: usize,
        joints: usize,
        scale: f32,
    },
    /// Wavering beams from the caster to the target.
    Beam {
        creator: usize,
        beams: usize,
        joints: usize,
        wander: f32,
        twists: f32,
        speed: f32,
        width: f32,
    },
    /// Atoms circle their parent over a sphere around it.
    Orbit {
        radius: FloatSource,
        theta: f32,
        phi: f32,
    },
    /// A patch of surface carried by its parent.
    Patch {
        size: FloatSource,
    },
    /// How strongly a collection shows.
    Strength {
        alpha: f32,
    },
    /// Atoms come to rest on the land.
    Collide,
    Wind {
        speed: f32,
    },
    SetScale {
        source: FloatSource,
    },
}

#[derive(Clone, Debug)]
struct RuleEntry {
    group: usize,
    rule: Rule,
    condition: Condition,
    stop_on_close: bool,
}

/// An effect file compiled into rules.
#[derive(Debug)]
pub struct EffectKind {
    initially_created: Vec<usize>,
    max_age: f32,
    delete_on_close: bool,
    creators: Vec<Creator>,
    rules: Vec<RuleEntry>,
}

fn compile(file: &EffectFile) -> EffectKind {
    let by_name: HashMap<&str, &Class> = file
        .classes
        .iter()
        .map(|class| (class.name.as_str(), class))
        .collect();
    let mut creators = Vec::new();
    let mut creator_index: HashMap<String, usize> = HashMap::new();
    let mut creator_of = |class: &Class, prop: &str| -> usize {
        let Some(name) = class.text(prop) else {
            return usize::MAX;
        };
        if let Some(index) = creator_index.get(name) {
            return *index;
        }
        let made = by_name
            .get(name)
            .map(|class| creator(class))
            .unwrap_or(Creator {
                look: Look::None,
                color: [1.0; 4],
                scale: 1.0,
            });
        creators.push(made);
        creator_index.insert(name.to_owned(), creators.len() - 1);
        creators.len() - 1
    };
    let float_source = |name: Option<&str>| -> Option<FloatSource> {
        let class = by_name.get(name?)?;
        Some(match class.kind.as_str() {
            "ConstFloatProvider" => FloatSource::Const(class.number("ConstValue", 0.0)),
            // A cast's strength is always full here.
            "MagnitudeFloatProvider" | "MagnitudeTimesStrengthFloatProvider" => {
                FloatSource::Magnitude {
                    scale: class.number("ScaleBy", 1.0),
                    min: class.number("Minimum", f32::MIN),
                    max: class.number("Maximum", f32::MAX),
                }
            }
            _ => FloatSource::Const(class.number("ScaleBy", 1.0)),
        })
    };
    let condition = |name: Option<&str>| -> Condition {
        let Some(name) = name else {
            return Condition::ALWAYS;
        };
        let Some(class) = by_name.get(name) else {
            return Condition::NEVER;
        };
        let test = match class.kind.as_str() {
            "EventAlways" | "EventConditionTrueWhenEnabled" => Test::Always,
            "EventConditionTrueOnCloseDown" => Test::ClosedDown,
            "EventConditionCollectionLimitedTime" => Test::CollectionBetween(
                class.number("StartTime", 0.0),
                class.number("StopTime", f32::MAX),
            ),
            "EventConditionCollectionDelay" => {
                Test::CollectionAfter(class.number("DelayTime", 0.0))
            }
            // Atom ages are told by their collection's here.
            "EventConditionAtomLimitedTime" | "EventConditionCollectionLimitedTimeAtom" => {
                Test::CollectionBetween(
                    class.number("StartTime", 0.0),
                    class.number("StopTime", f32::MAX),
                )
            }
            "EventConditionAtomDelay" => Test::CollectionAfter(class.number("DelayTime", 0.0)),
            "EventConditionAtomInUse" | "EC_CollectionShouldBeEmitting" => Test::Always,
            // Deflections, water, speeds and the like are not tracked:
            // they never happen, though an inverted test of them holds.
            _ => Test::Never,
        };
        Condition {
            test,
            invert: class.flag("InvertResponse"),
        }
    };
    let next = |class: &Class| -> Vec<usize> {
        class
            .list("NextGroups")
            .iter()
            .filter(|g| **g >= 0)
            .map(|g| *g as usize)
            .collect()
    };
    let mut rules = Vec::new();
    for class in &file.classes {
        let n = |name: &str, default: f32| class.number(name, default);
        let rule = match class.kind.as_str() {
            "CreateRuleAnAtom" => Rule::Create {
                offset: Vec3::new(n("OffsetX", 0.0), n("OffsetY", 0.0), n("OffsetZ", 0.0)),
                creator: creator_of(class, "PCreator"),
                next: next(class),
                scale: float_source(class.text("InitScaleFP")),
            },
            "CreateRuleSphere" => Rule::Sphere {
                count: n("NumAtoms", 1.0).max(0.0) as usize,
                radius: n("Radius", 0.0),
                creator: creator_of(class, "PCreator"),
                next: next(class),
            },
            "CreateRuleFusedSphericalExplode" => Rule::Explode {
                count: n("NumAtoms", 1.0).max(0.0) as usize,
                speed: (
                    float_source(class.text("MinSpeed")).map_or(0.0, |s| s.value(1.0)),
                    float_source(class.text("MaxSpeed")).map_or(10.0, |s| s.value(1.0)),
                ),
                hemisphere: class.flag("OnlyHemisphere"),
                creator: creator_of(class, "PCreator"),
                next: next(class),
            },
            "EmitterRuleSimple"
            | "EmitterRuleConical"
            | "DiskEmitter"
            | "SpreadingDiskEmitter"
            | "UR_WillowWisp" => {
                let how = match class.kind.as_str() {
                    "EmitterRuleConical" => Emission::Cone {
                        spread: n("Spread", 1.0),
                        radius: n("Radius", 0.0),
                    },
                    "DiskEmitter" => Emission::Disk {
                        radius: n("Radius", 0.0),
                        height: n("Height", 0.0),
                    },
                    "SpreadingDiskEmitter" => Emission::SpreadingDisk {
                        from: n("StartRadius", 0.0),
                        to: n("StopRadius", 0.0),
                        t0: n("StartTime", 0.0),
                        t1: n("StopTime", 1.0),
                    },
                    "UR_WillowWisp" => Emission::Wisp {
                        die_age: n("DieAge", 2.0),
                    },
                    _ => Emission::Point,
                };
                // Willow wisps emit as fast as their atoms die.
                let rate = match how {
                    Emission::Wisp { die_age } => n("MaxAtoms", 10.0) / die_age.max(0.1),
                    _ => n("EmissionFreq", 1.0),
                };
                Rule::Emit {
                    how,
                    rate,
                    max_alive: n("MaxAtoms", -1.0) as i32,
                    max_total: n("MaxTotalAtomsToEmit", -1.0) as i32,
                    speed: n("Speed", 0.0),
                    creator: creator_of(class, "PCreator"),
                    next: next(class),
                    landed: class
                        .text("EmitConditionOfParent")
                        .is_some_and(|name| name.starts_with("EventConditionAtomBelowHeight")),
                }
            }
            "ER_GlintsOnTarget" | "ER_EmitFromParentAtom" | "ER_BurstFromParentAtom" => {
                Rule::Glints {
                    creator: creator_of(
                        class,
                        if class.kind == "ER_GlintsOnTarget" {
                            "GlintCreator"
                        } else {
                            "PCreator"
                        },
                    ),
                    burst: (class.kind == "ER_BurstFromParentAtom").then_some(BURST_SPEED),
                    max: n("MaxAtoms", 1.0).max(0.0) as usize,
                    peak: n("AtomAgeMaxSize", 0.2),
                    life: n("AtomAgeZeroSize", 1.0),
                    alpha: n("MaxAlpha", 255.0) / 255.0,
                }
            }
            "UpdateRuleGravity" | "UpdateRuleGravityWithFloor" => Rule::Gravity {
                gravity: n("Gravity", 0.0),
                max_speed: n("MaxSpeed", 100.0),
                damping: if class.flag("UseDamping") {
                    n("Damping", 0.0)
                } else {
                    0.0
                },
                floor: class.kind == "UpdateRuleGravityWithFloor",
                drag: n("GroundDrag", 0.0),
            },
            "UR_ChangeScale" => Rule::ChangeScale {
                from: n("StartScale", 1.0),
                to: n("StopScale", 1.0),
                t0: n("StartTime", 0.0),
                t1: n("StopTime", 1.0),
            },
            "AR_FadeAlpha" => Rule::FadeAlpha {
                from: n("StartAlpha", 255.0) / 255.0,
                to: n("StopAlpha", 0.0) / 255.0,
                t0: n("StartTime", 0.0),
                t1: n("StopTime", 1.0),
            },
            "AR_FadeCollectionAlpha" => Rule::FadeCollection {
                from: n("StartAlpha", 255.0) / 255.0,
                to: n("StopAlpha", 0.0) / 255.0,
                t0: n("StartTime", 0.0),
                t1: n("StopTime", 1.0),
                after_close: class.flag("TimesAreAfterCloseDown"),
            },
            "AR_FadeOutOnceConditionTrue" => {
                let start = condition(class.text("ConditionStartFadeOut"));
                rules.push(RuleEntry {
                    group: class.group(),
                    rule: Rule::FadeOnCondition {
                        seconds: n("TimeToFadeOut", 1.0),
                        alpha: class.flag("FadeAlpha"),
                        shrink: class.flag("ShrinkScale"),
                    },
                    condition: start,
                    stop_on_close: false,
                });
                continue;
            }
            "RemoveRuleOldAgeOnly" => Rule::RemoveOld {
                age: n("DieAge", 1.0),
            },
            "RemoveRuleAfterCloseDown" => Rule::RemoveAfterClose {
                delay: n("Delay", 0.0),
            },
            "UR_FollowParent" | "FollowOrigin" => Rule::Follow,
            "CreateWithInitialDirection" => Rule::Throw {
                creator: creator_of(class, "PCreator"),
                next: next(class),
            },
            "UR_SphereSurfaceTracer" => Rule::Orbit {
                radius: float_source(class.text("ScaleSphereRadius"))
                    .unwrap_or(FloatSource::Const(n("SphereRadius", 1.0))),
                theta: n("ThetaSpeed", 1.0),
                phi: n("PhiSpeed", 1.0),
            },
            "UR_VapourEndEffect" => Rule::Patch {
                size: float_source(class.text("ScaleFactor")).unwrap_or(FloatSource::Const(1.0)),
            },
            // The original shows a shield's strength here.
            "SetCollectionAlpha" => Rule::Strength {
                alpha: SHIELD_ALPHA,
            },
            "UR_AtomsAtEPTarget" => Rule::Ring {
                count: n("NumExtraPoints", 0.0).clamp(0.0, 31.0) as usize + 1,
                creator: creator_of(class, "PCreator"),
                next: next(class),
            },
            "UR_Trail" => Rule::Trail {
                creator: creator_of(class, "PCreator"),
                atoms: n("NumAtoms", 1.0).clamp(1.0, 64.0) as usize,
                length: n("MaxTrailLength", 1.0),
                tail_scale: 1.0 - n("FadeTailScale", 0.0).clamp(0.0, 1.0),
            },
            "UR_Lightning" => Rule::Bolts {
                creator: creator_of(class, "PCreator"),
                reach: float_source(class.text("SearchRadius")).map_or(20.0, |s| s.value(1.0)),
                count: n("MaxLightningObjectsAtOnce", 1.0).clamp(1.0, 8.0) as usize,
                joints: n("MaxJointsPerFork", 10.0).clamp(2.0, 32.0) as usize,
                scale: n("ForkScale", 1.0),
            },
            "UR_SimpleBeam" => Rule::Beam {
                creator: creator_of(class, "PCreator"),
                beams: n("NumBeams", 1.0).clamp(1.0, 8.0) as usize,
                joints: n("MaxJointsPerFork", 20.0).clamp(2.0, 32.0) as usize,
                wander: n("RandomFrac", 1.0),
                twists: n("WiggleFreq", 1.0),
                speed: n("WiggleSpeed", 1.0),
                width: n("ForkScaleMax", 1.0),
            },
            "UR_CloudGather" => Rule::Clouds {
                count: n("NumAtoms", 1.0).clamp(1.0, 32.0) as usize,
                creator: creator_of(class, "PCreator"),
                radius: float_source(class.text("RadiusFloatProvider"))
                    .unwrap_or(FloatSource::Const(n("MaxRadius", 30.0))),
                height: float_source(class.text("CloudHeight")).unwrap_or(FloatSource::Const(30.0)),
                scale: float_source(class.text("ScaleFloatProvider"))
                    .unwrap_or(FloatSource::Const(0.3)),
                shade: (n("MinColor", 90.0) + n("MaxColor", 90.0)) / 510.0,
                alpha: n("MaxAlpha", 180.0) / 255.0,
                form: n("TimeToForm", 10.0).max(0.1),
                spin: n("MaxAngularSpeed", 0.0),
                strikes: n("LightningGroup", 0.0) as usize,
                delay: n("LightningDelay", 10.0),
                life: n("LightningLife", 0.3),
            },
            "LandscapeCollide" => Rule::Collide,
            "UR_GustyWind" => Rule::Wind {
                speed: n("WindSpeed", 0.0),
            },
            "SetScale" => match float_source(class.text("Scale")) {
                Some(source) => Rule::SetScale { source },
                None => continue,
            },
            // Rules that make the effect's first atoms in their own way:
            // on an object, toward a target, from the hand. Here they all
            // make one atom where the effect is.
            _ if class.props.contains_key("NextGroups") => {
                // Sprinkles fall from the hand, above where they are cast.
                let lift = if class.kind == "UR_HandSprinkle" {
                    HAND_HEIGHT
                } else {
                    0.0
                };
                Rule::Create {
                    offset: Vec3::new(
                        n("OffsetX", 0.0),
                        n("OffsetY", 0.0) + lift,
                        n("OffsetZ", 0.0),
                    ),
                    creator: creator_of(class, "PCreator"),
                    next: next(class),
                    scale: None,
                }
            }
            _ => continue,
        };
        rules.push(RuleEntry {
            group: class.group(),
            rule,
            condition: condition(class.text("Condition")),
            stop_on_close: class.flag("RemoveOnCloseDown"),
        });
    }
    EffectKind {
        initially_created: file.initially_created.clone(),
        max_age: file.max_age,
        delete_on_close: file.delete_on_close,
        creators,
        rules,
    }
}

/// Loads effect files from an installation, once each.
#[derive(Default)]
pub struct EffectLibrary {
    folder: PathBuf,
    kinds: HashMap<String, Option<Arc<EffectKind>>>,
}

impl EffectLibrary {
    pub fn new(install: &Path) -> Self {
        Self {
            folder: install.join("Data/Spells/ZSpellFiles"),
            kinds: HashMap::new(),
        }
    }

    /// The effect `name`, such as `SF_Smoke`.
    pub fn get(&mut self, name: &str) -> Option<Arc<EffectKind>> {
        if let Some(kind) = self.kinds.get(name) {
            return kind.clone();
        }
        let kind = find_file(&self.folder, &format!("{name}_txt.zzz"))
            .and_then(|path| fs::read(path).ok())
            .and_then(|bytes| unpack(&bytes).ok())
            .map(|text| Arc::new(compile(&parse_effect(&String::from_utf8_lossy(&text)))));
        if kind.is_none() {
            eprintln!("No spell effect {name}");
        }
        self.kinds.insert(name.to_owned(), kind.clone());
        kind
    }
}

#[derive(Clone, Debug)]
struct Atom {
    id: u64,
    creator: usize,
    position: Vec3,
    velocity: Vec3,
    /// Where it sits relative to its parent, for atoms that follow.
    offset: Vec3,
    age: f32,
    scale: f32,
    base_scale: f32,
    /// How bright its colour is.
    shade: f32,
    alpha: f32,
    fade_from: Option<f32>,
    /// How much of its size is left to it and to what it made.
    shrink: f32,
    frame: f32,
    removed: bool,
    /// Thrown and not yet landed.
    flying: bool,
    /// Which way its surface faces, if it has one.
    facing: Option<Vec3>,
}

#[derive(Clone, Debug)]
struct Collection {
    group: usize,
    parent: Option<u64>,
    atoms: Vec<Atom>,
    age: f32,
    alpha: f32,
    /// Fractional emissions owed, and atoms emitted, per emitter rule.
    owed: HashMap<usize, f32>,
    emitted: HashMap<usize, i32>,
    created: bool,
    removed: bool,
    /// Removed because the effect closed down.
    closed_out: bool,
    /// How much its parents have shrunk, and the point they shrink towards.
    shrink: (f32, Vec3),
    /// Where the parent has been, newest first, for trails.
    path: Vec<Vec3>,
}

/// How fast a ring of atoms goes round, in radians per second.
const RING_SPEED: f32 = 1.5;
/// Turns that scatter points evenly around a sphere.
const GOLDEN_ANGLE: f32 = 2.399_963;
/// Spreads seeds that differ little.
const MIX: u64 = 0x9E37_79B9_7F4A_7C15;

/// A small random generator, so effects need no outside crate.
#[derive(Clone, Debug)]
struct Random(u64);

impl Random {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    fn signed(&mut self) -> f32 {
        self.next() * 2.0 - 1.0
    }

    fn direction(&mut self) -> Vec3 {
        loop {
            let v = Vec3::new(self.signed(), self.signed(), self.signed());
            let length = v.length();
            if length > 0.01 && length <= 1.0 {
                return v / length;
            }
        }
    }
}

/// How far from their target glints appear, in game units.
const GLINT_REACH: f32 = 1.5;
/// How high above the land the hand casts from, in game units.
const HAND_HEIGHT: f32 = 12.0;
/// How strongly a shield's surface shows.
const SHIELD_ALPHA: f32 = 0.7;
/// The width of the sheets chain textures are columns of, in texels.
const CHAIN_SHEET: f32 = 256.0;
/// How fast a thrown spell crosses the ground, and its least flight time.
const THROW_SPEED: f32 = 70.0;
const THROW_SECONDS: f32 = 0.8;
/// How far across a storm's cloud is for each unit of its listed size.
const CLOUD_SPREAD: f32 = 7.0;
/// How wide a storm is when its cast gives no radius.
const STORM_RADIUS: f32 = 30.0;
/// How long one layer of a storm waits between strikes, in seconds.
const STRIKE_EVERY: f32 = 1.4;
/// How often lightning takes a new shape, per second.
const BOLT_RATE: f32 = 12.0;
/// How long a closing beam takes to fade, in seconds.
const BEAM_FADE: f32 = 1.0;
/// How far up a beam with nowhere to come from reaches.
const BEAM_HEIGHT: f32 = 60.0;
/// How fast a burst of sparkles leaves its object.
const BURST_SPEED: f32 = 8.0;

/// One running effect.
pub struct Effect {
    kind: Arc<EffectKind>,
    pub origin: Vec3,
    /// Where it is cast from, if not on the spot.
    pub source: Option<Vec3>,
    seed: u64,
    /// How strong or wide the spell is.
    pub magnitude: f32,
    age: f32,
    closed: Option<f32>,
    collections: Vec<Collection>,
    next_atom: u64,
    random: Random,
}

/// A ribbon an effect asks to be drawn this frame, in game coordinates.
pub struct Chain<'a> {
    pub look: &'a Look,
    pub points: Vec<Vec3>,
    pub width: f32,
    pub color: [f32; 4],
    /// How far its texture has slid along it, in repeats.
    pub scroll: f32,
    /// Which of the sheet's frames side by side it shows.
    pub variant: u32,
}

/// One thing an effect asks to be drawn this frame, in game coordinates.
pub struct Draw<'a> {
    /// Tells the effect's atoms apart for as long as they live.
    pub id: u64,
    pub look: &'a Look,
    pub position: Vec3,
    pub size: f32,
    pub color: [f32; 4],
    pub frame: u32,
    pub facing: Option<Vec3>,
}

fn ramp(age: f32, t0: f32, t1: f32, from: f32, to: f32) -> f32 {
    if t1 <= t0 {
        return if age >= t0 { to } else { from };
    }
    from + (to - from) * ((age - t0) / (t1 - t0)).clamp(0.0, 1.0)
}

impl Effect {
    pub fn new(kind: Arc<EffectKind>, origin: Vec3, seed: u64) -> Self {
        let collections = kind
            .initially_created
            .iter()
            .map(|group| Collection::new(*group, None))
            .collect();
        Self {
            kind,
            origin,
            source: None,
            seed,
            magnitude: 1.0,
            age: 0.0,
            closed: None,
            collections,
            next_atom: 1,
            random: Random(seed.wrapping_mul(MIX) | 1),
        }
    }

    /// Starts the effect's wind-down; it finishes once its atoms are gone.
    pub fn close_down(&mut self) {
        self.closed.get_or_insert(self.age);
        if self.kind.delete_on_close {
            self.collections.clear();
        }
    }

    pub fn is_closing(&self) -> bool {
        self.closed.is_some()
    }

    /// Whether the effect has nothing left to show.
    pub fn finished(&self) -> bool {
        match self.closed {
            // Invisible anchor atoms may outlive what they carried.
            Some(at) => {
                (self.draws().next().is_none() && self.age - at > BEAM_FADE) || self.age - at > 20.0
            }
            None => self.kind.max_age > 0.0 && self.age > self.kind.max_age,
        }
    }

    fn holds(&self, condition: Condition, collection: &Collection) -> bool {
        let result = match condition.test {
            Test::Always => true,
            Test::Never => false,
            Test::ClosedDown => self.closed.is_some(),
            Test::CollectionBetween(t0, t1) => collection.age >= t0 && collection.age <= t1,
            Test::CollectionAfter(delay) => collection.age >= delay,
        };
        result != condition.invert
    }

    fn atom(&mut self, creator: usize, position: Vec3, velocity: Vec3, scale: f32) -> Atom {
        let id = self.next_atom;
        self.next_atom += 1;
        let (base, frame) = match self.kind.creators.get(creator) {
            Some(made) => {
                let frame = match &made.look {
                    Look::Sprite {
                        frames,
                        random_start: true,
                        ..
                    } => (self.random.next() * *frames as f32).floor(),
                    _ => 0.0,
                };
                (made.scale, frame)
            }
            None => (1.0, 0.0),
        };
        Atom {
            id,
            creator,
            position,
            velocity,
            offset: Vec3::ZERO,
            age: 0.0,
            scale: 1.0,
            shade: 1.0,
            base_scale: base * scale,
            alpha: 1.0,
            fade_from: None,
            shrink: 1.0,
            frame,
            removed: false,
            flying: false,
            facing: None,
        }
    }

    /// How much `atom` and everything above it have shrunk, and towards
    /// where. One whose maker is gone keeps its size.
    fn shrink_of(&self, atom: Option<u64>) -> (f32, Vec3) {
        let whole = (1.0, Vec3::ZERO);
        let Some(id) = atom else {
            return whole;
        };
        self.collections
            .iter()
            .find_map(|c| {
                let atom = c.atoms.iter().find(|a| a.id == id)?;
                let (above, centre) = c.shrink;
                let centre = if atom.shrink < 1.0 {
                    atom.position
                } else {
                    centre
                };
                Some((above * atom.shrink, centre))
            })
            .unwrap_or(whole)
    }

    fn position_of(&self, atom: Option<u64>) -> Option<Vec3> {
        let Some(id) = atom else {
            return Some(self.origin);
        };
        self.collections
            .iter()
            .flat_map(|c| &c.atoms)
            .find(|a| a.id == id && !a.removed)
            .map(|a| a.position)
    }

    fn is_flying(&self, atom: Option<u64>) -> bool {
        atom.is_some_and(|id| {
            self.collections
                .iter()
                .flat_map(|c| &c.atoms)
                .any(|a| a.id == id && a.flying)
        })
    }

    fn facing_of(&self, atom: Option<u64>) -> Option<Vec3> {
        let id = atom?;
        self.collections
            .iter()
            .flat_map(|c| &c.atoms)
            .find(|a| a.id == id)
            .and_then(|a| a.facing)
    }

    /// Advances the effect by `seconds`. `ground` gives the land's height.
    pub fn update(&mut self, seconds: f32, ground: &dyn Fn(f32, f32) -> f32) {
        self.age += seconds;
        let kind = self.kind.clone();
        let closed = self.closed.is_some();
        let mut index = 0;
        while index < self.collections.len() {
            if self.collections[index].removed {
                index += 1;
                continue;
            }
            self.collections[index].shrink = self.shrink_of(self.collections[index].parent);
            let parent_position = self.position_of(self.collections[index].parent);
            let parent_facing = self.facing_of(self.collections[index].parent);
            let first = !self.collections[index].created;
            self.collections[index].created = true;
            self.collections[index].age += seconds;
            let group = self.collections[index].group;
            let mut new_collections = Vec::new();
            for (rule_index, entry) in kind.rules.iter().enumerate() {
                if entry.group != group || (closed && entry.stop_on_close) {
                    continue;
                }
                let applies = self.holds(entry.condition, &self.collections[index]);
                match &entry.rule {
                    Rule::Create {
                        offset,
                        creator,
                        next,
                        scale,
                    } if first && applies => {
                        let at = parent_position.unwrap_or(self.origin) + *offset;
                        let scale = scale.map_or(1.0, |s| s.value(self.magnitude));
                        let mut atom = self.atom(*creator, at, Vec3::ZERO, scale);
                        atom.offset = *offset;
                        new_collections.extend(next.iter().map(|g| (*g, atom.id)));
                        self.collections[index].atoms.push(atom);
                    }
                    &Rule::Clouds {
                        count,
                        creator,
                        radius,
                        height,
                        scale,
                        shade,
                        alpha,
                        form,
                        spin,
                        ..
                    } if applies => {
                        // A cast with no radius of its own still makes a storm.
                        let magnitude = self.magnitude.max(STORM_RADIUS);
                        // A cloud's size is its own, not its shadow map's pitch.
                        let pitch = match self.kind.creators.get(creator) {
                            Some(Creator {
                                look: Look::Mist { pitch, .. },
                                ..
                            }) => *pitch,
                            _ => 1.0,
                        };
                        while self.collections[index].atoms.len() < count {
                            let size = (0.8 + 0.2 * self.random.next()) * CLOUD_SPREAD / pitch;
                            let mut atom = self.atom(creator, self.origin, Vec3::ZERO, 1.0);
                            atom.base_scale *= scale.value(magnitude) * size;
                            atom.shade = shade;
                            self.collections[index].atoms.push(atom);
                        }
                        let age = self.collections[index].age;
                        let formed = (age / form).min(1.0);
                        for (i, atom) in self.collections[index].atoms.iter_mut().enumerate() {
                            let share = (i as f32 + 0.5) / count as f32;
                            let around = i as f32 * GOLDEN_ANGLE + age * spin;
                            // They come in from twice as far.
                            let out = radius.value(magnitude) * share.sqrt() * (2.0 - formed);
                            atom.position = self.origin
                                + Vec3::new(around.cos(), 0.0, around.sin()) * out
                                + Vec3::Y * height.value(magnitude);
                            atom.alpha = alpha * formed;
                        }
                    }
                    Rule::Throw { creator, next } if first && applies => {
                        let at = self.source.unwrap_or(self.origin);
                        let mut atom = self.atom(*creator, at, Vec3::ZERO, 1.0);
                        if let Some(from) = self.source {
                            // The arc that comes down on the target.
                            let gravity = kind.gravity(group);
                            let span = self.origin - from;
                            let time = (span.length() / THROW_SPEED).max(THROW_SECONDS);
                            atom.velocity = span / time + Vec3::Y * gravity * time * 0.5;
                            atom.flying = true;
                        }
                        new_collections.extend(next.iter().map(|g| (*g, atom.id)));
                        self.collections[index].atoms.push(atom);
                    }
                    Rule::Trail {
                        creator,
                        atoms,
                        length,
                        tail_scale,
                    } if applies => {
                        let Some(head) = parent_position else {
                            self.collections[index].atoms.clear();
                            continue;
                        };
                        while self.collections[index].atoms.len() < *atoms {
                            let atom = self.atom(*creator, head, Vec3::ZERO, 1.0);
                            self.collections[index].atoms.push(atom);
                        }
                        let collection = &mut self.collections[index];
                        collection.path.insert(0, head);
                        let spacing = length / *atoms as f32;
                        let path = &mut collection.path;
                        let mut walked = 0.0;
                        let mut end = 1;
                        while end < path.len() && walked < *length {
                            walked += path[end].distance(path[end - 1]);
                            end += 1;
                        }
                        path.truncate(end);
                        for (i, atom) in collection.atoms.iter_mut().enumerate() {
                            let back = spacing * (i + 1) as f32;
                            atom.position = along(path, back);
                            let share = back / length.max(0.01);
                            atom.scale = 1.0 + (tail_scale - 1.0) * share;
                            // Nothing shows until the parent has moved away.
                            atom.alpha = if back > walked { 0.0 } else { 1.0 - share };
                        }
                    }
                    Rule::Ring {
                        count,
                        creator,
                        next,
                    } if applies => {
                        let centre = parent_position.unwrap_or(self.origin);
                        if first {
                            for _ in 0..*count {
                                let atom = self.atom(*creator, centre, Vec3::ZERO, 1.0);
                                new_collections.extend(next.iter().map(|g| (*g, atom.id)));
                                self.collections[index].atoms.push(atom);
                            }
                        }
                        let radius = self.magnitude;
                        for (i, atom) in self.collections[index].atoms.iter_mut().enumerate() {
                            let angle = i as f32 / *count as f32 * std::f32::consts::TAU
                                + self.age * RING_SPEED;
                            let (x, z) = (
                                centre.x + angle.cos() * radius,
                                centre.z + angle.sin() * radius,
                            );
                            atom.position = Vec3::new(x, ground(x, z) + 1.0, z);
                        }
                    }
                    Rule::Sphere {
                        count,
                        radius,
                        creator,
                        next,
                    } if first && applies => {
                        let centre = parent_position.unwrap_or(self.origin);
                        for _ in 0..*count {
                            let offset = self.random.direction() * *radius;
                            let mut atom = self.atom(*creator, centre + offset, Vec3::ZERO, 1.0);
                            atom.offset = offset;
                            new_collections.extend(next.iter().map(|g| (*g, atom.id)));
                            self.collections[index].atoms.push(atom);
                        }
                    }
                    Rule::Explode {
                        count,
                        speed,
                        hemisphere,
                        creator,
                        next,
                    } if first && applies => {
                        let centre = parent_position.unwrap_or(self.origin);
                        for _ in 0..*count {
                            let mut direction = self.random.direction();
                            if *hemisphere {
                                direction.y = direction.y.abs();
                            }
                            let pace = speed.0 + (speed.1 - speed.0) * self.random.next();
                            let atom = self.atom(*creator, centre, direction * pace, 1.0);
                            new_collections.extend(next.iter().map(|g| (*g, atom.id)));
                            self.collections[index].atoms.push(atom);
                        }
                    }
                    Rule::Glints {
                        creator,
                        burst,
                        max,
                        peak,
                        life,
                        alpha,
                    } if applies => {
                        let centre = parent_position.unwrap_or(self.origin);
                        let mut atoms = std::mem::take(&mut self.collections[index].atoms);
                        for atom in atoms.iter_mut().filter(|a| a.creator == *creator) {
                            atom.scale = if atom.age < *peak {
                                (atom.age / peak.max(0.01)).max(0.0)
                            } else {
                                ramp(atom.age, *peak, *life, 1.0, 0.0)
                            };
                            atom.alpha = *alpha;
                            if atom.age >= *life {
                                atom.removed = true;
                            }
                        }
                        let alive = atoms
                            .iter()
                            .filter(|a| a.creator == *creator && !a.removed)
                            .count();
                        // A burst goes off once; glints are topped up.
                        let wanted = match burst {
                            Some(_) if first => *max,
                            Some(_) => 0,
                            None => max.saturating_sub(alive),
                        };
                        for _ in 0..wanted {
                            let direction = self.random.direction();
                            let offset = direction * GLINT_REACH;
                            let velocity = burst.map_or(Vec3::ZERO, |speed| {
                                (direction + Vec3::Y).normalize_or_zero() * speed
                            });
                            let mut atom = self.atom(*creator, centre + offset, velocity, 1.0);
                            if burst.is_none() {
                                // Stagger them so they do not flare together.
                                atom.age = -self.random.next() * life;
                            }
                            atom.scale = 0.0;
                            atoms.push(atom);
                        }
                        self.collections[index].atoms = atoms;
                    }
                    Rule::Emit {
                        how,
                        rate,
                        max_alive,
                        max_total,
                        speed,
                        creator,
                        next,
                        landed,
                    } if applies => {
                        if *landed && self.is_flying(self.collections[index].parent) {
                            continue;
                        }
                        let Some(centre) = parent_position else {
                            continue;
                        };
                        let collection = &mut self.collections[index];
                        let owed = collection.owed.entry(rule_index).or_default();
                        *owed += rate * seconds;
                        let mut count = owed.floor() as i32;
                        *owed -= count as f32;
                        let alive = collection.atoms.iter().filter(|a| !a.removed).count() as i32;
                        if *max_alive >= 0 {
                            count = count.min(*max_alive - alive);
                        }
                        let emitted = *collection.emitted.get(&rule_index).unwrap_or(&0);
                        if *max_total >= 0 {
                            count = count.min(*max_total - emitted);
                        }
                        let age = collection.age;
                        for _ in 0..count.max(0) {
                            let (offset, velocity) = match *how {
                                Emission::Point => (Vec3::ZERO, Vec3::Y * *speed),
                                Emission::Cone { spread, radius } => {
                                    let sideways =
                                        Vec2::new(self.random.signed(), self.random.signed())
                                            * spread
                                            * 0.5;
                                    let direction =
                                        Vec3::new(sideways.x, 1.0, sideways.y).normalize();
                                    let place =
                                        Vec2::new(self.random.signed(), self.random.signed())
                                            * radius
                                            * 0.5;
                                    (
                                        Vec3::new(place.x, 0.0, place.y),
                                        direction * *speed * (0.5 + self.random.next()),
                                    )
                                }
                                Emission::Disk { radius, height } => {
                                    let angle = self.random.next() * std::f32::consts::TAU;
                                    let reach = radius * self.random.next().sqrt();
                                    (
                                        Vec3::new(
                                            angle.cos() * reach,
                                            height * self.random.next(),
                                            angle.sin() * reach,
                                        ),
                                        Vec3::Y * *speed,
                                    )
                                }
                                Emission::SpreadingDisk { from, to, t0, t1 } => {
                                    let angle = self.random.next() * std::f32::consts::TAU;
                                    let reach = ramp(age, t0, t1, from, to);
                                    (
                                        Vec3::new(angle.cos() * reach, 0.0, angle.sin() * reach),
                                        Vec3::ZERO,
                                    )
                                }
                                Emission::Wisp { .. } => {
                                    (Vec3::ZERO, self.random.direction() * speed.max(0.5))
                                }
                            };
                            let atom = self.atom(*creator, centre + offset, velocity, 1.0);
                            new_collections.extend(next.iter().map(|g| (*g, atom.id)));
                            self.collections[index].atoms.push(atom);
                        }
                        *self.collections[index]
                            .emitted
                            .entry(rule_index)
                            .or_default() += count.max(0);
                        if let Emission::Wisp { die_age } = how {
                            for atom in &mut self.collections[index].atoms {
                                if atom.age > *die_age {
                                    atom.removed = true;
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            // Update rules act on every atom of the collection.
            let collection_age = self.collections[index].age;
            let close_age = self.closed.map(|at| self.age - at);
            for entry in kind.rules.iter() {
                if entry.group != group || (closed && entry.stop_on_close) {
                    continue;
                }
                let applies = self.holds(entry.condition, &self.collections[index]);
                let collection = &mut self.collections[index];
                match entry.rule {
                    Rule::Gravity {
                        gravity,
                        max_speed,
                        damping,
                        floor,
                        drag,
                    } if applies => {
                        for atom in &mut collection.atoms {
                            atom.velocity.y -= gravity * seconds;
                            // A thrown atom keeps to its arc until it lands.
                            if !atom.flying {
                                atom.velocity *= (1.0 - damping * seconds).max(0.0);
                                atom.velocity = atom.velocity.clamp_length_max(max_speed);
                            }
                            if floor {
                                let land = ground(atom.position.x, atom.position.z);
                                if atom.position.y < land {
                                    if atom.flying {
                                        atom.flying = false;
                                        atom.velocity *= 0.25;
                                    }
                                    atom.position.y = land;
                                    atom.velocity.y = atom.velocity.y.abs() * 0.1;
                                    // The ground soon stops what slides on it.
                                    let slide = Vec2::new(atom.velocity.x, atom.velocity.z);
                                    let slide = slide.move_towards(Vec2::ZERO, drag * seconds);
                                    atom.velocity.x = slide.x;
                                    atom.velocity.z = slide.y;
                                }
                            }
                        }
                    }
                    Rule::ChangeScale { from, to, t0, t1 } if applies => {
                        for atom in &mut collection.atoms {
                            atom.scale = ramp(atom.age, t0, t1, from, to);
                        }
                    }
                    Rule::FadeAlpha { from, to, t0, t1 } if applies => {
                        for atom in &mut collection.atoms {
                            atom.alpha = ramp(atom.age, t0, t1, from, to);
                        }
                    }
                    Rule::Strength { alpha } if applies => collection.alpha = alpha,
                    Rule::Orbit { radius, theta, phi } if applies => {
                        let centre = parent_position.unwrap_or(self.origin);
                        let radius = radius.value(self.magnitude);
                        let count = collection.atoms.len().max(1) as f32;
                        for (i, atom) in collection.atoms.iter_mut().enumerate() {
                            // Spread evenly from pole to pole, then circling.
                            let share = (i as f32 + 0.5) / count;
                            let around = i as f32 * GOLDEN_ANGLE + self.age * theta;
                            let tilt = (1.0 - 2.0 * share).acos() + (self.age * phi).sin() * 0.3;
                            let out = Vec3::new(
                                tilt.sin() * around.cos(),
                                tilt.cos(),
                                tilt.sin() * around.sin(),
                            );
                            atom.position = centre + out * radius;
                            atom.velocity = Vec3::ZERO;
                            atom.facing = Some(out);
                        }
                    }
                    Rule::Patch { size } if applies => {
                        let size = size.value(self.magnitude);
                        for atom in &mut collection.atoms {
                            atom.position = parent_position.unwrap_or(self.origin);
                            atom.facing = parent_facing;
                            atom.scale = size;
                        }
                    }
                    Rule::FadeCollection {
                        from,
                        to,
                        t0,
                        t1,
                        after_close,
                    } if applies => {
                        let age = if after_close {
                            close_age
                        } else {
                            Some(collection_age)
                        };
                        if let Some(age) = age {
                            collection.alpha = ramp(age, t0, t1, from, to);
                        }
                    }
                    Rule::FadeOnCondition {
                        seconds: span,
                        alpha,
                        shrink,
                    } if applies => {
                        for atom in &mut collection.atoms {
                            let from = *atom.fade_from.get_or_insert(atom.age);
                            let left = ramp(atom.age - from, 0.0, span, 1.0, 0.0);
                            if alpha {
                                atom.alpha = left;
                            }
                            if shrink {
                                atom.shrink = left;
                            }
                        }
                    }
                    Rule::RemoveOld { age } if applies => {
                        for atom in &mut collection.atoms {
                            if atom.age > age {
                                atom.removed = true;
                            }
                        }
                    }
                    Rule::RemoveAfterClose { delay } if applies => {
                        if close_age.is_some_and(|age| age >= delay) {
                            collection.removed = true;
                            collection.closed_out = true;
                        }
                    }
                    Rule::Collide if applies => {
                        for atom in &mut collection.atoms {
                            let land = ground(atom.position.x, atom.position.z);
                            if atom.position.y < land {
                                atom.position.y = land;
                                atom.velocity = Vec3::ZERO;
                            }
                        }
                    }
                    Rule::Wind { speed } if applies => {
                        for atom in &mut collection.atoms {
                            atom.velocity.x += speed * 0.05 * seconds;
                        }
                    }
                    Rule::SetScale { source } if applies => {
                        let value = source.value(self.magnitude);
                        for atom in &mut collection.atoms {
                            if atom.age == 0.0 {
                                atom.base_scale *= value;
                            }
                        }
                    }
                    _ => {}
                }
            }
            let follows = kind
                .rules
                .iter()
                .any(|entry| entry.group == group && matches!(entry.rule, Rule::Follow));
            let collection = &mut self.collections[index];
            for atom in &mut collection.atoms {
                atom.age += seconds;
                if follows {
                    if let Some(parent) = parent_position {
                        atom.position = parent + atom.offset;
                    }
                } else {
                    atom.position += atom.velocity * seconds;
                }
                if let Some(Creator {
                    look:
                        Look::Sprite {
                            frames,
                            rate,
                            looping,
                            ..
                        },
                    ..
                }) = kind.creators.get(atom.creator)
                {
                    atom.frame += rate * seconds;
                    let frames = *frames as f32;
                    atom.frame = if *looping {
                        atom.frame.rem_euclid(frames)
                    } else {
                        atom.frame.min(frames - 1.0)
                    };
                }
            }
            collection.atoms.retain(|atom| !atom.removed);
            // A collection whose parent is gone stops once it empties.
            if parent_position.is_none() && collection.atoms.is_empty() {
                collection.removed = true;
            }
            for (group, parent) in new_collections {
                self.collections.push(Collection::new(group, Some(parent)));
            }
            index += 1;
        }
        self.remove_orphans();
        self.collections.retain(|c| !c.removed);
    }

    /// What a closed-down collection made goes with it, unless it has its
    /// own way of ending.
    fn remove_orphans(&mut self) {
        let mut gone = HashSet::new();
        // Parents come before what they made.
        for collection in &mut self.collections {
            let orphaned = collection.parent.is_some_and(|id| gone.contains(&id))
                && !self.kind.ends_itself(collection.group);
            if orphaned || collection.closed_out {
                collection.removed = true;
                gone.extend(collection.atoms.iter().map(|atom| atom.id));
            }
        }
    }

    /// The ribbons to draw now: lightning and beams.
    pub fn chains(&self, ground: &dyn Fn(f32, f32) -> f32) -> Vec<Chain<'_>> {
        let mut chains = Vec::new();
        let closed_for = self.closed.map(|at| self.age - at);
        for collection in &self.collections {
            for entry in &self.kind.rules {
                if entry.group != collection.group || !self.holds(entry.condition, collection) {
                    continue;
                }
                match entry.rule {
                    Rule::Bolts {
                        creator,
                        reach,
                        count,
                        joints,
                        scale,
                    } if closed_for.is_none() => {
                        let Some(made) = self.kind.creators.get(creator) else {
                            continue;
                        };
                        let from = self.source.unwrap_or(self.origin + Vec3::Y * BEAM_HEIGHT);
                        let beat = (self.age * BOLT_RATE) as u64;
                        let mut random = Random((self.seed ^ beat << 20).wrapping_mul(MIX) | 1);
                        for bolt in 0..count {
                            // The first strikes the target itself.
                            let spread = if bolt == 0 { 0.0 } else { reach * 0.25 };
                            let to = near(&mut random, self.origin, spread, ground);
                            fork_bolt(
                                &mut chains,
                                &made.look,
                                made.color,
                                (from, to),
                                (joints, scale),
                                bolt,
                                &mut random,
                            );
                        }
                    }
                    Rule::Clouds {
                        radius,
                        height,
                        strikes,
                        delay,
                        life,
                        ..
                    } if closed_for.is_none() && collection.age > delay => {
                        let since = collection.age - delay;
                        // Each flash lasts `life`, out of step with the next layer.
                        let turn = since + entry.group as f32 * STRIKE_EVERY * 0.5;
                        if turn.rem_euclid(STRIKE_EVERY) > life {
                            continue;
                        }
                        let bolts = self.kind.rules.iter().find_map(|e| match e.rule {
                            Rule::Bolts {
                                creator,
                                joints,
                                scale,
                                ..
                            } if e.group == strikes => Some((creator, joints, scale)),
                            _ => None,
                        });
                        let Some((creator, joints, scale)) = bolts else {
                            continue;
                        };
                        let Some(made) = self.kind.creators.get(creator) else {
                            continue;
                        };
                        let magnitude = self.magnitude.max(STORM_RADIUS);
                        let flash = (turn / STRIKE_EVERY) as u64 * 16 + entry.group as u64;
                        let mut random = Random((self.seed ^ flash << 20).wrapping_mul(MIX) | 1);
                        let reach = radius.value(magnitude);
                        let from = near(&mut random, self.origin, reach * 0.6, ground);
                        let from = from.with_y(self.origin.y + height.value(magnitude));
                        let to = near(&mut random, self.origin, reach, ground);
                        fork_bolt(
                            &mut chains,
                            &made.look,
                            made.color,
                            (from, to),
                            (joints, scale),
                            flash as usize,
                            &mut random,
                        );
                    }
                    Rule::Beam {
                        creator,
                        beams,
                        joints,
                        wander,
                        twists,
                        speed,
                        width,
                    } => {
                        let Some(made) = self.kind.creators.get(creator) else {
                            continue;
                        };
                        let alpha = 1.0 - closed_for.unwrap_or(0.0) / BEAM_FADE;
                        if alpha <= 0.0 {
                            continue;
                        }
                        let (from, to) = match self.source {
                            Some(from) => (from, self.origin),
                            None => (self.origin + Vec3::Y * BEAM_HEIGHT, self.origin),
                        };
                        let along = (to - from).normalize_or(Vec3::Y);
                        let side = along.any_orthonormal_vector();
                        let up = along.cross(side);
                        let mut color = made.color;
                        // Beam files give a faint alpha the original adds up.
                        color[3] = alpha;
                        for beam in 0..beams {
                            let turn = beam as f32 / beams as f32 * std::f32::consts::TAU;
                            let points = (0..=joints)
                                .map(|joint| {
                                    let t = joint as f32 / joints as f32;
                                    let phase = turn + t * twists + self.age * speed;
                                    let swell = (t * std::f32::consts::PI).sin() * wander;
                                    from.lerp(to, t)
                                        + (side * phase.cos() + up * phase.sin()) * swell
                                })
                                .collect();
                            chains.push(Chain {
                                look: &made.look,
                                points,
                                width,
                                color,
                                scroll: self.age,
                                variant: 0,
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
        chains
    }

    /// What to draw now.
    pub fn draws(&self) -> impl Iterator<Item = Draw<'_>> {
        self.collections.iter().flat_map(move |collection| {
            collection.atoms.iter().filter_map(move |atom| {
                let creator = self.kind.creators.get(atom.creator)?;
                if matches!(creator.look, Look::None | Look::Chain { .. }) {
                    return None;
                }
                let mut color = creator.color;
                for channel in &mut color[..3] {
                    *channel *= atom.shade;
                }
                color[3] *= atom.alpha * collection.alpha;
                let (shrunk, centre) = collection.shrink;
                Some(Draw {
                    id: atom.id,
                    look: &creator.look,
                    position: centre.lerp(atom.position, shrunk),
                    size: atom.base_scale * atom.scale * atom.shrink * shrunk,
                    color,
                    frame: atom.frame as u32,
                    facing: atom.facing,
                })
            })
        })
    }
}

impl EffectKind {
    /// Whether the atoms of `group` age or fade away by themselves.
    fn ends_itself(&self, group: usize) -> bool {
        self.rules.iter().any(|entry| {
            entry.group == group
                && matches!(
                    entry.rule,
                    Rule::RemoveOld { .. }
                        | Rule::RemoveAfterClose { .. }
                        | Rule::FadeAlpha { .. }
                        | Rule::FadeCollection { .. }
                        | Rule::FadeOnCondition { .. }
                )
        })
    }

    /// The fall of the atoms in `group`.
    fn gravity(&self, group: usize) -> f32 {
        self.rules
            .iter()
            .find_map(|entry| match entry.rule {
                Rule::Gravity { gravity, .. } if entry.group == group => Some(gravity),
                _ => None,
            })
            .unwrap_or(0.0)
    }
}

/// A point on the land at random within `spread` of `centre`.
fn near(random: &mut Random, centre: Vec3, spread: f32, ground: &dyn Fn(f32, f32) -> f32) -> Vec3 {
    let angle = random.next() * std::f32::consts::TAU;
    let distance = random.next().sqrt() * spread;
    let x = centre.x + angle.cos() * distance;
    let z = centre.z + angle.sin() * distance;
    Vec3::new(x, ground(x, z), z)
}

/// Adds a bolt of lightning and the fork that leaves it part of the way down.
fn fork_bolt<'a>(
    chains: &mut Vec<Chain<'a>>,
    look: &'a Look,
    color: [f32; 4],
    (from, to): (Vec3, Vec3),
    (joints, scale): (usize, f32),
    bolt: usize,
    random: &mut Random,
) {
    let points = jagged(random, from, to, joints, 0.06);
    let split = points[points.len() / 2];
    let side = random.direction() * from.distance(to) * 0.2;
    let fork = jagged(random, split, to + side, joints / 2, 0.08);
    for (points, width) in [(points, scale * 0.4), (fork, scale * 0.2)] {
        chains.push(Chain {
            look,
            points,
            width,
            color,
            scroll: 0.0,
            variant: (bolt % 4) as u32,
        });
    }
}

/// The point `back` units along a path from its first point.
fn along(path: &[Vec3], back: f32) -> Vec3 {
    let mut left = back;
    for pair in path.windows(2) {
        let step = pair[0].distance(pair[1]);
        if step >= left && step > 0.0 {
            return pair[0].lerp(pair[1], left / step);
        }
        left -= step;
    }
    path.last().copied().unwrap_or_default()
}

/// A broken line from `from` to `to`, its joints pushed aside by up to
/// `ragged` of its length.
fn jagged(random: &mut Random, from: Vec3, to: Vec3, joints: usize, ragged: f32) -> Vec<Vec3> {
    let joints = joints.max(2);
    let reach = from.distance(to) * ragged;
    (0..=joints)
        .map(|joint| {
            let t = joint as f32 / joints as f32;
            let swell = (t * std::f32::consts::PI).sin().max(0.0);
            from.lerp(to, t) + random.direction() * reach * swell * random.next()
        })
        .collect()
}

impl Collection {
    fn new(group: usize, parent: Option<u64>) -> Self {
        Self {
            group,
            parent,
            atoms: Vec::new(),
            age: 0.0,
            alpha: 1.0,
            path: Vec::new(),
            owed: HashMap::new(),
            emitted: HashMap::new(),
            created: false,
            removed: false,
            closed_out: false,
            shrink: (1.0, Vec3::ZERO),
        }
    }
}

/// Reads a spell texture: 8-bit RGB with its alpha in a twin file whose
/// name ends in `a`, or full alpha if there is none. Returns the side
/// length and RGBA pixels.
pub fn read_texture(install: &Path, name: &str) -> io::Result<(u32, Vec<u8>)> {
    let missing = || io::Error::new(io::ErrorKind::NotFound, format!("no texture {name}"));
    let path = find_file(install, name).ok_or_else(missing)?;
    let rgb = fs::read(&path)?;
    let side = ((rgb.len() / 3) as f64).sqrt() as usize;
    if side == 0 || side * side * 3 != rgb.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{name} is not a square RGB image"),
        ));
    }
    let stem = name
        .rsplit_once('.')
        .map_or(name.to_owned(), |(stem, ext)| format!("{stem}a.{ext}"));
    let alpha = find_file(install, &stem)
        .and_then(|path| fs::read(path).ok())
        .filter(|alpha| alpha.len() == side * side);
    let mut pixels = Vec::with_capacity(side * side * 4);
    for i in 0..side * side {
        pixels.extend_from_slice(&rgb[i * 3..i * 3 + 3]);
        pixels.push(alpha.as_ref().map_or(255, |a| a[i]));
    }
    Ok((side as u32, pixels))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMOKE: &str = "BEGINPROPERTIES\r
PROPERTY InitiallyCreated ARRAY SIZE 3 1 0 0 \r
ENDPROPERTIES\r
BEGINCLASS CreateRuleAnAtom Root\r
BEGINPROPERTIES\r
PROPERTY Group INTEGER 0\r
PROPERTY NextGroups ARRAY SIZE 1 1 \r
PROPERTY PCreator PERSIS_PNTR Point\r
ENDPROPERTIES\r
ENDCLASS\r
BEGINCLASS ParticlePointCreator Point\r
BEGINPROPERTIES\r
ENDPROPERTIES\r
ENDCLASS\r
BEGINCLASS DiskEmitter Puffs\r
BEGINPROPERTIES\r
PROPERTY EmissionFreq FLOAT 10\r
PROPERTY Group INTEGER 1\r
PROPERTY MaxAtoms INTEGER 4\r
PROPERTY PCreator PERSIS_PNTR Sprite\r
PROPERTY Radius FLOAT 1\r
PROPERTY RemoveOnCloseDown BOOL 1\r
ENDPROPERTIES\r
ENDCLASS\r
BEGINCLASS ParticleSpriteCreator Sprite\r
BEGINPROPERTIES\r
PROPERTY NumFrames INTEGER 32\r
PROPERTY TextureFileName STRING .\\Data\\Textures\\S_SpriteSheet3.raw\r
ENDPROPERTIES\r
ENDCLASS\r
BEGINCLASS RemoveRuleOldAgeOnly Old\r
BEGINPROPERTIES\r
PROPERTY DieAge FLOAT 1\r
PROPERTY Group INTEGER 1\r
ENDPROPERTIES\r
ENDCLASS\r
";

    #[test]
    fn emits_until_closed_then_empties() {
        let kind = Arc::new(compile(&parse_effect(SMOKE)));
        let mut effect = Effect::new(kind, Vec3::new(10.0, 0.0, 10.0), 7);
        let flat = |_: f32, _: f32| 0.0;
        for _ in 0..10 {
            effect.update(0.1, &flat);
        }
        let puffs = effect.draws().count();
        assert_eq!(puffs, 4, "the emitter keeps at most four puffs");
        effect.close_down();
        for _ in 0..20 {
            effect.update(0.1, &flat);
        }
        assert_eq!(effect.draws().count(), 0);
        assert!(effect.finished());
    }
}

#[cfg(test)]
mod close_down_tests {
    use super::*;

    /// A root atom, removed a second after close down, that makes a sprite.
    const TWO_LEVELS: &str = "\
BEGINPROPERTIES
PROPERTY InitiallyCreated ARRAY SIZE 2 1 0
ENDPROPERTIES
BEGINCLASS ParticleSpriteCreator Sprite
BEGINPROPERTIES
PROPERTY TextureFileName STRING spark.raw
ENDPROPERTIES
ENDCLASS
BEGINCLASS CreateRuleAnAtom Root
BEGINPROPERTIES
PROPERTY Group INTEGER 0
PROPERTY NextGroups ARRAY SIZE 1 1
PROPERTY PCreator PERSIS_PNTR NULL_STRING
ENDPROPERTIES
ENDCLASS
BEGINCLASS CreateRuleAnAtom Child
BEGINPROPERTIES
PROPERTY Group INTEGER 1
PROPERTY PCreator PERSIS_PNTR Sprite
ENDPROPERTIES
ENDCLASS
BEGINCLASS RemoveRuleAfterCloseDown Remove
BEGINPROPERTIES
PROPERTY Group INTEGER 0
PROPERTY Delay FLOAT 1
ENDPROPERTIES
ENDCLASS
";

    #[test]
    fn removing_a_closed_root_removes_what_it_made() {
        let kind = Arc::new(compile(&parse_effect(TWO_LEVELS)));
        let mut effect = Effect::new(kind, Vec3::ZERO, 1);
        let flat = |_: f32, _: f32| 0.0;
        for _ in 0..5 {
            effect.update(0.1, &flat);
        }
        assert_eq!(effect.draws().count(), 1);
        effect.close_down();
        for _ in 0..20 {
            effect.update(0.1, &flat);
        }
        assert_eq!(effect.draws().count(), 0);
        assert!(effect.finished());
    }

    #[test]
    fn what_a_shrinking_root_made_shrinks_with_it() {
        let shrinking = "BEGINCLASS EventConditionTrueOnCloseDown Closed\n\
            BEGINPROPERTIES\nPROPERTY InvertResponse BOOL 0\nENDPROPERTIES\nENDCLASS\n\
            BEGINCLASS AR_FadeOutOnceConditionTrue Shrink\nBEGINPROPERTIES\n\
            PROPERTY ConditionStartFadeOut PERSIS_PNTR Closed\nPROPERTY Group INTEGER 0\n\
            PROPERTY TimeToFadeOut FLOAT 2\nPROPERTY ShrinkScale BOOL 1\n\
            ENDPROPERTIES\nENDCLASS\n";
        let text = TWO_LEVELS.replace("FLOAT 1\n", "FLOAT 3\n") + shrinking;
        let kind = Arc::new(compile(&parse_effect(&text)));
        let mut effect = Effect::new(kind, Vec3::ZERO, 1);
        let flat = |_: f32, _: f32| 0.0;
        for _ in 0..5 {
            effect.update(0.1, &flat);
        }
        let whole = effect.draws().next().unwrap().size;
        effect.close_down();
        for _ in 0..10 {
            effect.update(0.1, &flat);
        }
        let part = effect.draws().next().unwrap().size;
        assert!(part < whole * 0.8 && part > 0.0, "{part} of {whole}");
    }

    #[test]
    fn an_effect_deleted_on_close_down_vanishes_at_once() {
        let text = TWO_LEVELS.replace(
            "BEGINPROPERTIES\nPROPERTY InitiallyCreated",
            "BEGINPROPERTIES\nPROPERTY DeleteOnCloseDown BOOL 1\nPROPERTY InitiallyCreated",
        );
        let kind = Arc::new(compile(&parse_effect(&text)));
        let mut effect = Effect::new(kind, Vec3::ZERO, 1);
        effect.update(0.1, &|_, _| 0.0);
        effect.update(0.1, &|_, _| 0.0);
        assert_eq!(effect.draws().count(), 1);
        effect.close_down();
        assert_eq!(effect.draws().count(), 0);
    }
}

#[cfg(test)]
mod install_tests {
    use super::*;

    /// Runs every effect in an installation for a few seconds and prints
    /// what each draws. Set `RUST_BW1_INSTALL` to the installation.
    #[test]
    #[ignore]
    fn every_effect_draws_something() {
        let Ok(install) = std::env::var("RUST_BW1_INSTALL") else {
            return;
        };
        let install = PathBuf::from(install);
        let mut library = EffectLibrary::new(&install);
        let mut names: Vec<String> = fs::read_dir(install.join("Data/Spells/ZSpellFiles"))
            .unwrap()
            .filter_map(|entry| {
                let name = entry.ok()?.file_name().into_string().ok()?;
                Some(name.strip_suffix("_txt.zzz")?.to_owned())
            })
            .collect();
        names.sort();
        let flat = |_: f32, _: f32| 0.0;
        for name in names {
            let kind = library.get(&name).unwrap();
            let mut effect = Effect::new(kind.clone(), Vec3::ZERO, 3);
            let mut most = 0;
            for _ in 0..20 {
                effect.update(0.1, &flat);
                most = most.max(effect.draws().count());
            }
            let detail = std::env::var("EFFECT_DETAIL").is_ok_and(|n| n == name);
            let looks: Vec<String> = effect
                .draws()
                .take(if detail { 100 } else { 2 })
                .map(|d| {
                    let look = match d.look {
                        Look::Sprite { texture, first, .. } => format!("sprite {texture} {first}"),
                        Look::Mesh { name, .. } => format!("mesh {name}"),
                        Look::LightMap { texture, .. } => format!("light {texture}"),
                        Look::Chain { texture, .. } => format!("chain {texture}"),
                        Look::Mist { pitch, .. } => format!("mist {pitch}"),
                        Look::None => "none".into(),
                    };
                    format!(
                        "{look} at {:.1?} size {:.1} alpha {:.2}",
                        d.position, d.size, d.color[3]
                    )
                })
                .collect();
            println!(
                "{name:40} rules {:3} creators {:2} most {most:4} {looks:?}",
                kind.rules.len(),
                kind.creators.len()
            );
        }
    }
}

mod animals;
mod creatures;
mod decor;
mod footprints;
mod layered;
mod script_models;
mod special_statics;
mod temple_glows;
mod villagers;

pub(crate) use animals::AnimalAnimationPlugin;
pub use creatures::{CreatureActivity, CreatureAnimationPlugin};
pub use footprints::{Footprint, FootprintPlugin, Ground};
pub use layered::{Doing, Grasp, LayeredAnimationPlugin, LayeredRig};
pub use script_models::{Look, ModelAssets, ModelLibrary};
pub use temple_glows::Glow;
mod fields;
pub use fields::Crop;
pub use villagers::{AnimationMode, VillagerAnimationPlugin, VillagerPlayback};

use std::{collections::BTreeMap, fs, io, path::Path};

use avian3d::prelude::Collider;
use bevy::{
    asset::RenderAssetUsages,
    image::{ImageAddressMode, ImageSampler, ImageSamplerDescriptor},
    mesh::{
        Indices, PrimitiveTopology, VertexAttributeValues, skinning::SkinnedMeshInverseBindposes,
    },
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

use crate::{
    land_animals::{Animal, AnimalKind},
    land_physics::{DeadTree, RockModel, tree_body},
    land_spells::damage_target,
    land_villages::{
        Obstacle, Resident, ResidentOrigin, VillageBuilding, VillageMap, VillagerMotion,
    },
    legacy::Landscape,
};

const TREE_TABLE: InfoTable = InfoTable {
    start: 221800,
    stride: 302,
    count: 23,
    mesh: 232,
};
const FEATURE_TABLE: InfoTable = InfoTable {
    start: 233078,
    stride: 276,
    count: 76,
    mesh: 264,
};
const MOBILE_STATIC_TABLE: InfoTable = InfoTable {
    start: 267756,
    stride: 284,
    count: 61,
    mesh: 264,
};
const FOREST_TABLE: InfoTable = InfoTable {
    start: 548884,
    stride: 280,
    count: 4,
    mesh: 264,
};

const ABODE_TABLE: InfoTable = InfoTable {
    start: 76528,
    stride: 440,
    count: 144,
    mesh: 324,
};
const ABODE_NAME: usize = 272;
const ABODE_TRIBE: usize = 320;
const TRIBES: [&str; 9] = [
    "CELTIC", "AFRICAN", "AZTEC", "JAPANESE", "INDIAN", "EGYPTIAN", "GREEK", "NORSE", "TIBETAN",
];

struct InfoTable {
    start: usize,
    stride: usize,
    count: usize,
    mesh: usize,
}

impl InfoTable {
    fn record<'a>(&self, info: &'a [u8], index: usize) -> io::Result<&'a [u8]> {
        if index >= self.count {
            return Err(invalid(
                "prop type index is outside the supported info table",
            ));
        }
        let start = self.start + index * self.stride;
        section(info, start, 1, self.stride)
    }

    fn record_by_name<'a>(&self, info: &'a [u8], name: &str) -> io::Result<&'a [u8]> {
        for index in 0..self.count {
            let record = self.record(info, index)?;
            if record_name(record)?.eq_ignore_ascii_case(name) {
                return Ok(record);
            }
        }
        Err(invalid(format!("no original mesh mapping for {name}")))
    }
}

struct Placement {
    mesh: usize,
    kind: PropKind,
    transform: Transform,
}

#[derive(Clone, Copy)]
enum PropKind {
    Tree,
    DeadTree,
    Rock,
    Forest,
    Building { timber: bool },
    Static,
    Field,
    Citadel(usize),
    WorshipSite(usize),
    Villager(villagers::WalkClip, ResidentOrigin),
    Animal(AnimalKind, Option<usize>),
}

struct ModelPart {
    mesh: Mesh,
    skin: Option<u32>,
    material: StandardMaterial,
}

struct Model {
    parts: Vec<ModelPart>,
    rig: Option<villagers::Rig>,
    /// For a mesh skinned in model space, each joint's inverse bind pose.
    inverse_binds: Option<Vec<Mat4>>,
    footprint: Option<footprints::FootprintData>,
}

impl Model {
    fn points(&self) -> impl Iterator<Item = Vec3> + '_ {
        self.parts
            .iter()
            .filter_map(|part| part.mesh.attribute(Mesh::ATTRIBUTE_POSITION)?.as_float3())
            .flatten()
            .map(|&position| Vec3::from_array(position))
    }

    fn bounds(&self) -> (Vec3, Vec3) {
        self.points().fold(
            (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
            |(min, max), point| (min.min(point), max.max(point)),
        )
    }
}

struct ThrowableRock {
    mesh: usize,
    collider: Collider,
    visual: Transform,
}

impl ThrowableRock {
    fn from_model(mesh: usize, model: &Model) -> io::Result<Self> {
        let (min, max) = model.bounds();
        let center = (min + max) * 0.5;
        let diameter = (max - min).max_element();
        if !diameter.is_finite() || diameter <= 0.0 {
            return Err(invalid("throwable rock has invalid mesh bounds"));
        }
        let scale = 2.8 / diameter;
        let hull: Vec<_> = model
            .points()
            .map(|point| (point - center) * scale)
            .collect();
        let collider = Collider::convex_hull(&hull)
            .ok_or_else(|| invalid("throwable rock has no usable convex hull"))?;
        Ok(Self {
            mesh,
            collider,
            visual: Transform::from_translation(-center * scale).with_scale(Vec3::splat(scale)),
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum TextureSource {
    Archive(u32),
    Citadel,
}

impl TextureSource {
    fn for_part(mesh: usize, skin: u32) -> Self {
        match (mesh, skin) {
            (
                special_statics::CITADEL_EXTERIOR | special_statics::WORSHIP_ENCLOSURE,
                special_statics::CITADEL_SKIN,
            ) => Self::Citadel,
            _ => Self::Archive(skin),
        }
    }
}

/// Where a prop was placed by the land script, so a script object at the
/// same spot can drive it.
#[derive(Component, Clone, Copy)]
pub struct PropOrigin(pub Vec3);

#[derive(Resource)]
pub struct LandProps {
    placements: Vec<Placement>,
    models: BTreeMap<usize, Model>,
    textures: BTreeMap<TextureSource, Image>,
    animations: villagers::VillagerAnimations,
    animal_animations: animals::AnimalAnimations,
    throwable_rock: Option<ThrowableRock>,
    villages: Option<VillageMap>,
}

impl LandProps {
    pub fn read(
        install: &Path,
        script: &Path,
        land: &Landscape,
        physics: bool,
    ) -> io::Result<Self> {
        let map = fs::read(script)?;
        let info_bytes = fs::read(install.join("Scripts/info.dat"))?;
        let mesh_bytes = fs::read(install.join("Data/AllMeshes.g3d"))?;
        let pack = Pack::read(&mesh_bytes)?;
        let info_pack = Pack::read(&info_bytes)?;
        let info = info_pack.get(b"Info")?;
        // Offsets below describe the retail 1.20/1.42 info layout.
        for (table, name) in [
            (TREE_TABLE, "Beech Tree"),
            (FEATURE_TABLE, "Aztec Olmechead Feature"),
            (MOBILE_STATIC_TABLE, "Short Celtic Fence"),
            (FOREST_TABLE, "BigForest1"),
        ] {
            if record_name(table.record(info, 0)?)? != name {
                return Err(invalid("unsupported Scripts/info.dat prop table layout"));
            }
        }

        let first_abode = ABODE_TABLE.record(info, 0)?;
        if record_name(&first_abode[ABODE_NAME..])? != "ABODE_A"
            || word(first_abode, ABODE_TRIBE)? != 0
        {
            return Err(invalid("unsupported Scripts/info.dat abode table layout"));
        }

        villagers::validate_info(info)?;
        let animations = villagers::VillagerAnimations::read(install)?;
        let animal_animations = animals::AnimalAnimations::read(install)?;
        let map = String::from_utf8_lossy(&map);
        let villages = physics.then(|| VillageMap::read(&map, land)).transpose()?;
        let mut placements = Vec::new();
        for (line, entry) in map.lines().enumerate() {
            if let Some(prop) = parse_placement(entry, info, land).map_err(|error| {
                invalid(format!("{} line {}: {error}", script.display(), line + 1))
            })? {
                placements.push(prop);
            }
        }
        let enclosure = if placements
            .iter()
            .any(|prop| matches!(prop.kind, PropKind::WorshipSite(_)))
        {
            let mesh =
                special_statics::standalone_model(install, special_statics::WORSHIP_ENCLOSURE)?;
            let walls = special_statics::worship_enclosures(&mut placements, &mesh)?;
            placements.extend(walls);
            Some(mesh)
        } else {
            None
        };

        let archive = MeshDirectory::read(&pack)?;
        let throwable_mesh = physics
            .then(|| {
                word(
                    MOBILE_STATIC_TABLE.record_by_name(info, "Rock Limestone")?,
                    MOBILE_STATIC_TABLE.mesh,
                )
            })
            .transpose()?;
        let mut models = BTreeMap::new();
        let mut textures = BTreeMap::new();
        for (mesh_id, kind) in placements
            .iter()
            .map(|prop| (prop.mesh, prop.kind))
            .chain(throwable_mesh.map(|mesh| (mesh, PropKind::Rock)))
        {
            if models.contains_key(&mesh_id) {
                continue;
            }
            let standalone;
            let citadel = matches!(
                mesh_id,
                special_statics::CITADEL_EXTERIOR | special_statics::WORSHIP_ENCLOSURE
            );
            let mesh = match mesh_id {
                special_statics::CITADEL_EXTERIOR => {
                    standalone = special_statics::standalone_model(install, mesh_id)?;
                    &standalone
                }
                special_statics::WORSHIP_ENCLOSURE => enclosure
                    .as_deref()
                    .ok_or_else(|| invalid("missing worship enclosure mesh"))?,
                _ => archive.model(mesh_id)?,
            };
            let finished = matches!(kind, PropKind::Building { .. }) || citadel;
            let animate_animal =
                matches!(kind, PropKind::Animal(..)) && animal_animations.has_model(mesh_id);
            let animated = matches!(kind, PropKind::Villager(..)) || animate_animal;
            let mut model = parse_mesh(mesh, finished, animated)
                .map_err(|error| invalid(format!("L3D mesh {mesh_id}: {error}")))?;
            if animate_animal
                && !model
                    .rig
                    .as_ref()
                    .is_some_and(|rig| animal_animations.matches_rig(mesh_id, rig))
            {
                model = parse_mesh(mesh, finished, false)
                    .map_err(|error| invalid(format!("L3D animal mesh {mesh_id}: {error}")))?;
            }
            if matches!(kind, PropKind::Villager(..))
                && !model
                    .rig
                    .as_ref()
                    .is_some_and(|rig| animations.matches_rig(rig))
            {
                return Err(invalid(format!(
                    "G3D mesh {mesh_id} has no compatible villager skeleton"
                )));
            }
            if mesh_id == special_statics::WORSHIP_ENCLOSURE {
                // The enclosure shares the citadel skin at runtime.
                for part in &mut model.parts {
                    part.skin = Some(special_statics::CITADEL_SKIN);
                }
            }
            for skin in model.parts.iter().filter_map(|part| part.skin) {
                let source = TextureSource::for_part(mesh_id, skin);
                if let std::collections::btree_map::Entry::Vacant(entry) = textures.entry(source) {
                    let image = match source {
                        TextureSource::Citadel => special_statics::citadel_texture(install)?,
                        TextureSource::Archive(id) => {
                            let name = format!("{id:x}");
                            read_texture(pack.get(name.as_bytes())?)?
                        }
                    };
                    entry.insert(image);
                }
            }
            models.insert(mesh_id, model);
        }
        let throwable_rock = throwable_mesh
            .map(|mesh| ThrowableRock::from_model(mesh, &models[&mesh]))
            .transpose()?;
        eprintln!(
            "Loaded scene: {} trees, {} rock placements, {} forest meshes, {} buildings, {} static props, {} villagers, {} animals ({} distinct models)",
            placements
                .iter()
                .filter(|prop| matches!(prop.kind, PropKind::Tree | PropKind::DeadTree))
                .count(),
            placements
                .iter()
                .filter(|prop| matches!(prop.kind, PropKind::Rock))
                .count(),
            placements
                .iter()
                .filter(|prop| matches!(prop.kind, PropKind::Forest))
                .count(),
            placements
                .iter()
                .filter(|prop| matches!(prop.kind, PropKind::Building { .. }))
                .count(),
            placements
                .iter()
                .filter(|prop| matches!(
                    prop.kind,
                    PropKind::Static | PropKind::Citadel(_) | PropKind::WorshipSite(_)
                ) && prop.mesh != special_statics::WORSHIP_ENCLOSURE)
                .count(),
            placements
                .iter()
                .filter(|prop| matches!(prop.kind, PropKind::Villager(..)))
                .count(),
            placements
                .iter()
                .filter(|prop| matches!(prop.kind, PropKind::Animal(..)))
                .count(),
            models.len(),
        );
        Ok(Self {
            placements,
            models,
            textures,
            animations,
            animal_animations,
            throwable_rock,
            villages,
        })
    }

    pub fn spawn(
        self,
        commands: &mut Commands,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<StandardMaterial>,
        images: &mut Assets<Image>,
        inverse_binds: &mut Assets<SkinnedMeshInverseBindposes>,
    ) -> Vec<Obstacle> {
        let physics = self.throwable_rock.is_some();
        let mut obstacles = Vec::new();
        let textures: BTreeMap<_, _> = self
            .textures
            .into_iter()
            .map(|(id, texture)| (id, images.add(texture)))
            .collect();
        let models: BTreeMap<_, _> = self
            .models
            .into_iter()
            .map(|(id, model)| {
                let bounds = (physics && !model.parts.is_empty()).then(|| model.bounds());
                let footprint = model
                    .footprint
                    .map(|footprint| footprint.upload(images, materials));
                let parts: Vec<_> = model
                    .parts
                    .into_iter()
                    .map(|mut part| {
                        part.material.base_color_texture = part
                            .skin
                            .map(|skin| textures[&TextureSource::for_part(id, skin)].clone());
                        (meshes.add(part.mesh), materials.add(part.material))
                    })
                    .collect();
                (id, (parts, model.rig, bounds, footprint))
            })
            .collect();

        if let Some(rock) = self.throwable_rock {
            commands.insert_resource(RockModel {
                parts: models[&rock.mesh].0.clone(),
                collider: rock.collider,
                visual: rock.visual,
            });
        }
        let mut identity_binds = BTreeMap::new();
        for (index, placement) in self.placements.into_iter().enumerate() {
            let (parts, rig, bounds, footprint) = &models[&placement.mesh];
            // Lays the model's footprint under the entity drawn for it.
            let painted = |commands: &mut Commands, entity: Entity| {
                if let Some(footprint) = footprint {
                    commands.entity(entity).insert(footprint.clone());
                }
            };
            if let (PropKind::Villager(walk, origin), Some(rig)) = (placement.kind, rig) {
                let bindposes = identity_binds.entry(rig.len()).or_insert_with(|| {
                    inverse_binds.add(SkinnedMeshInverseBindposes::from(vec![
                        Mat4::IDENTITY;
                        rig.len()
                    ]))
                });
                let entity = villagers::spawn(
                    commands,
                    placement.transform,
                    walk,
                    (rig, parts),
                    &self.animations,
                    bindposes.clone(),
                );
                commands
                    .entity(entity)
                    .insert(PropOrigin(placement.transform.translation));
                if physics {
                    commands
                        .entity(entity)
                        .insert((Resident::new(origin, index as u32), VillagerMotion::Idle));
                }
                continue;
            }
            if let PropKind::Animal(kind, town) = placement.kind {
                let entity = if let Some(rig) = rig {
                    let bindposes = identity_binds.entry(rig.len()).or_insert_with(|| {
                        inverse_binds.add(SkinnedMeshInverseBindposes::from(vec![
                            Mat4::IDENTITY;
                            rig.len()
                        ]))
                    });
                    animals::spawn(
                        commands,
                        placement.transform,
                        placement.mesh,
                        (rig, parts),
                        &self.animal_animations,
                        bindposes.clone(),
                    )
                } else {
                    commands
                        .spawn((placement.transform, Visibility::default()))
                        .with_children(|animal| {
                            for (mesh, material) in parts {
                                animal.spawn((
                                    Mesh3d(mesh.clone()),
                                    MeshMaterial3d(material.clone()),
                                ));
                            }
                        })
                        .id()
                };
                commands.entity(entity).insert((
                    Animal::new(kind, town, placement.transform.translation, index as u32),
                    PropOrigin(placement.transform.translation),
                ));
                continue;
            }
            if let (PropKind::Tree | PropKind::DeadTree, Some((min, max))) =
                (placement.kind, bounds)
            {
                let width = (max - min) * placement.transform.scale;
                let height = max.y * placement.transform.scale.y * 0.88;
                if height > 1.0 {
                    let radius = (width.x.min(width.z) * 0.065).clamp(0.24, 1.25);
                    let mut root = placement.transform;
                    root.scale = Vec3::ONE;
                    let mut tree = commands.spawn(tree_body(height, radius, root));
                    tree.insert(PropOrigin(placement.transform.translation));
                    if matches!(placement.kind, PropKind::DeadTree) {
                        tree.insert(DeadTree);
                    } else {
                        damage_target(
                            &mut tree,
                            *min * placement.transform.scale,
                            *max * placement.transform.scale,
                            true,
                            88.0,
                        );
                    }
                    tree.with_children(|tree| {
                        for (mesh, material) in parts {
                            tree.spawn((
                                Mesh3d(mesh.clone()),
                                MeshMaterial3d(material.clone()),
                                Transform::from_scale(placement.transform.scale),
                            ));
                        }
                    });
                    // The tree's root is unscaled; its footprint is not.
                    if let Some(footprint) = footprint {
                        tree.insert(footprint.scaled(placement.transform.scale.x));
                    }
                    continue;
                }
            }
            if let Some((min, max)) = bounds {
                let structure = match placement.kind {
                    PropKind::Building { timber } => {
                        Some((timber, if timber { 105.0 } else { 145.0 }))
                    }
                    PropKind::Citadel(_) => Some((false, 190.0)),
                    _ => None,
                };
                if let Some((timber, health)) = structure {
                    let (lo, hi) = world_footprint(*min, *max, placement.transform);
                    obstacles.push(Obstacle { min: lo, max: hi });
                    let mut actor = commands.spawn((
                        placement.transform,
                        Visibility::default(),
                        PropOrigin(placement.transform.translation),
                        VillageBuilding {
                            radius: (hi - lo).max_element() * 0.5,
                        },
                    ));
                    damage_target(&mut actor, *min, *max, timber, health);
                    actor.with_children(|structure| {
                        for (mesh, material) in parts {
                            structure
                                .spawn((Mesh3d(mesh.clone()), MeshMaterial3d(material.clone())));
                        }
                    });
                    let actor = actor.id();
                    painted(commands, actor);
                    continue;
                }
            }
            let crop = matches!(placement.kind, PropKind::Field)
                .then(|| Crop(parts.iter().map(|(_, material)| material.clone()).collect()));
            let prop = commands
                .spawn((
                    placement.transform,
                    Visibility::default(),
                    PropOrigin(placement.transform.translation),
                ))
                .with_children(|prop| {
                    for (mesh, material) in parts {
                        prop.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(material.clone())));
                    }
                })
                .id();
            painted(commands, prop);
            if let Some(crop) = crop {
                commands.entity(prop).insert(crop);
            }
        }
        if let Some(villages) = self.villages {
            commands.insert_resource(villages);
        }
        commands.insert_resource(self.animations);
        commands.insert_resource(self.animal_animations);
        obstacles
    }
}

fn world_footprint(min: Vec3, max: Vec3, transform: Transform) -> (Vec2, Vec2) {
    [
        (min.x, min.z),
        (min.x, max.z),
        (max.x, min.z),
        (max.x, max.z),
    ]
    .map(|(x, z)| transform.transform_point(Vec3::new(x, 0.0, z)).xz())
    .into_iter()
    .fold(
        (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY)),
        |(min, max), point| (min.min(point), max.max(point)),
    )
}

pub(crate) fn placement_arity(command: &str) -> Option<usize> {
    match command {
        "CREATE_NEW_TREE" | "CREATE_DEAD_TREE" | "CREATE_MOBILE_STATIC" | "CREATE_ABODE" => Some(7),
        "CREATE_TOWN_CENTRE" => Some(6),
        "CREATE_VILLAGER_POS" => Some(4),
        "CREATE_NEW_ANIMAL" => Some(5),
        "CREATE_NEW_FEATURE" | "CREATE_NEW_BIG_FOREST" => Some(5),
        _ => decor::arity(command).or_else(|| special_statics::arity(command)),
    }
}

pub(crate) struct PlacementAudit<'a> {
    info: &'a [u8],
    meshes: MeshDirectory<'a>,
    citadel: io::Result<Vec<u8>>,
}

impl<'a> PlacementAudit<'a> {
    pub fn new(install: &Path, info: &'a [u8], meshes: &'a [u8]) -> io::Result<Self> {
        Ok(Self {
            info: Pack::read(info)?.get(b"Info")?,
            meshes: MeshDirectory::read(&Pack::read(meshes)?)?,
            citadel: special_statics::standalone_model(install, special_statics::CITADEL_EXTERIOR),
        })
    }

    pub fn resolves(&self, line: &str, land: &Landscape) -> io::Result<bool> {
        let Some(placement) = parse_placement(line, self.info, land)? else {
            return Ok(false);
        };
        let mesh = if placement.mesh == special_statics::CITADEL_EXTERIOR {
            self.citadel
                .as_deref()
                .map_err(|error| invalid(error.to_string()))?
        } else {
            self.meshes.model(placement.mesh)?
        };
        if mesh.get(..4) != Some(b"L3D0") {
            return Err(invalid("invalid L3D mesh header"));
        }
        Ok(true)
    }
}

fn parse_placement(line: &str, info: &[u8], land: &Landscape) -> io::Result<Option<Placement>> {
    let Some((command, parameters)) = line.trim().split_once('(') else {
        return Ok(None);
    };
    let Some(expected) = placement_arity(command) else {
        return Ok(None);
    };
    let arguments = parameters
        .strip_suffix(')')
        .ok_or_else(|| invalid("unterminated prop placement"))?;
    let mut in_quotes = false;
    let values: Vec<_> = arguments
        .split(|character| match character {
            '"' => {
                in_quotes = !in_quotes;
                false
            }
            ',' => !in_quotes,
            _ => false,
        })
        .map(str::trim)
        .collect();
    if in_quotes || values.len() != expected {
        return Err(invalid("invalid prop arguments"));
    }
    if command == "CREATE_VILLAGER_POS" {
        return villagers::placement(&values, info, land).map(Some);
    }
    if command == "CREATE_NEW_ANIMAL" {
        return animals::placement(&values, info, land);
    }
    if decor::arity(command).is_some() {
        return decor::placement(command, &values, info, land);
    }
    if special_statics::arity(command).is_some() {
        return special_statics::placement(command, &values, info, land);
    }
    let string = |index: usize| {
        values[index]
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .ok_or_else(|| invalid("expected a quoted prop value"))
    };
    let number = |index: usize| parse_number(values[index]);
    let index = |arg: usize| values[arg].parse::<usize>().map_err(io::Error::other);

    let (position, offset, rotation, scale, kind, table, record) = match command {
        "CREATE_NEW_TREE" => (
            string(1)?,
            0.0,
            Quat::from_rotation_y(number(4)?),
            number(5)?,
            PropKind::Tree,
            TREE_TABLE,
            TREE_TABLE.record(info, index(2)?)?,
        ),
        "CREATE_DEAD_TREE" => (
            string(0)?,
            0.0,
            Quat::from_euler(EulerRot::XYZ, number(4)?, number(5)?, -number(6)?),
            number(3)?,
            PropKind::DeadTree,
            TREE_TABLE,
            TREE_TABLE.record_by_name(info, "Burnt Tree")?,
        ),
        "CREATE_NEW_BIG_FOREST" => (
            string(0)?,
            0.0,
            Quat::from_rotation_y(number(3)?),
            number(4)?,
            PropKind::Forest,
            FOREST_TABLE,
            FOREST_TABLE.record(info, index(1)?)?,
        ),
        "CREATE_ABODE" | "CREATE_TOWN_CENTRE" => {
            let name = string(2)?;
            (
                string(1)?,
                0.0,
                Quat::from_rotation_y(number(3)? * 0.001),
                number(4)? * 0.001,
                PropKind::Building {
                    timber: command == "CREATE_ABODE" && timber_abode(name),
                },
                ABODE_TABLE,
                abode_record(info, name)?,
            )
        }
        "CREATE_MOBILE_STATIC" => {
            let record = MOBILE_STATIC_TABLE.record(info, index(1)?)?;
            (
                string(0)?,
                number(2)?,
                Quat::from_euler(EulerRot::XYZ, number(3)?, number(4)?, -number(5)?),
                number(6)?,
                static_kind(record_name(record)?),
                MOBILE_STATIC_TABLE,
                record,
            )
        }
        _ => {
            let name = string(1)?;
            (
                string(0)?,
                0.0,
                Quat::from_rotation_y(number(2)? * 0.001),
                number(3)? * 0.001,
                static_kind(name),
                FEATURE_TABLE,
                FEATURE_TABLE.record_by_name(info, name)?,
            )
        }
    };
    let mesh = word(record, table.mesh)?;
    let position = ground_position(land, position)? + Vec3::Y * offset;
    if scale <= 0.0 {
        return Err(invalid("invalid prop scale"));
    }
    Ok(Some(Placement {
        mesh,
        kind,
        transform: Transform {
            translation: position,
            rotation,
            scale: Vec3::splat(scale),
        },
    }))
}

fn timber_abode(name: &str) -> bool {
    name.split_once("_ABODE_").is_some_and(|(tribe, kind)| {
        !matches!(tribe, "GREEK" | "EGYPTIAN" | "TIBETAN")
            && matches!(
                kind,
                "A" | "B" | "C" | "D" | "E" | "WORKSHOP" | "CRECHE" | "STORAGE_PIT"
            )
    })
}

fn abode_record<'a>(info: &'a [u8], name: &str) -> io::Result<&'a [u8]> {
    let (tribe, name) = name
        .split_once('_')
        .ok_or_else(|| invalid("expected a tribe-qualified abode name"))?;
    let tribe_id = TRIBES
        .iter()
        .position(|entry| entry.eq_ignore_ascii_case(tribe))
        .ok_or_else(|| invalid(format!("unknown abode tribe {tribe}")))?;
    for index in 0..ABODE_TABLE.count {
        let record = ABODE_TABLE.record(info, index)?;
        if word(record, ABODE_TRIBE)? == tribe_id
            && record_name(&record[ABODE_NAME..])?.eq_ignore_ascii_case(name)
        {
            return Ok(record);
        }
    }
    Err(invalid(format!(
        "no original mesh mapping for {tribe}_{name}"
    )))
}

fn ground_position(land: &Landscape, position: &str) -> io::Result<Vec3> {
    let (x, z) = position
        .split_once(',')
        .ok_or_else(|| invalid("expected an X,Z placement"))?;
    let (x, z) = (parse_number(x)?, parse_number(z)?);
    let height = land.height_at(x, z).unwrap_or(0.0);
    Ok(Vec3::new(x, height, -z))
}

fn parse_number(value: &str) -> io::Result<f32> {
    let number: f32 = value.trim().parse().map_err(io::Error::other)?;
    if !number.is_finite() {
        return Err(invalid("non-finite prop coordinate or scale"));
    }
    Ok(number)
}

fn static_kind(name: &str) -> PropKind {
    let name = name.to_ascii_lowercase();
    if ["rock", "boulder", "stone", "pilar"]
        .iter()
        .any(|word| name.contains(word))
    {
        PropKind::Rock
    } else {
        PropKind::Static
    }
}

fn record_name(record: &[u8]) -> io::Result<&str> {
    std::str::from_utf8(
        record[..48]
            .split(|&byte| byte == 0)
            .next()
            .unwrap_or_default(),
    )
    .map_err(io::Error::other)
}

struct Pack<'a>(BTreeMap<&'a [u8], &'a [u8]>);

impl<'a> Pack<'a> {
    fn read(bytes: &'a [u8]) -> io::Result<Self> {
        let mut bytes = bytes
            .strip_prefix(b"LiOnHeAd")
            .ok_or_else(|| invalid("invalid Lionhead pack header"))?;
        let mut blocks = BTreeMap::new();
        while !bytes.is_empty() {
            let header = section(bytes, 0, 1, 36)?;
            let size = word(header, 32)?;
            let name = header[..32]
                .split(|&byte| byte == 0)
                .next()
                .unwrap_or_default();
            blocks.insert(name, section(bytes, 36, 1, size)?);
            bytes = &bytes[36 + size..];
        }
        Ok(Self(blocks))
    }

    fn get(&self, name: &[u8]) -> io::Result<&'a [u8]> {
        self.0.get(name).copied().ok_or_else(|| {
            invalid(format!(
                "missing pack block {}",
                String::from_utf8_lossy(name)
            ))
        })
    }
}

struct MeshDirectory<'a> {
    archive: &'a [u8],
    offsets: &'a [u8],
}

impl<'a> MeshDirectory<'a> {
    fn read(pack: &Pack<'a>) -> io::Result<Self> {
        let archive = pack.get(b"MESHES")?;
        if archive.get(..4) != Some(b"MKJC") {
            return Err(invalid("invalid G3D mesh directory"));
        }
        Ok(Self {
            archive,
            offsets: section(archive, 8, word(archive, 4)?, 4)?,
        })
    }

    fn model(&self, id: usize) -> io::Result<&'a [u8]> {
        if id >= self.offsets.len() / 4 {
            return Err(invalid(format!(
                "mesh ID {id} is missing from AllMeshes.g3d"
            )));
        }
        let start = word(self.offsets, id * 4)?;
        let mesh = self
            .archive
            .get(start..)
            .ok_or_else(|| invalid("invalid G3D mesh offset"))?;
        section(mesh, 0, 1, word(mesh, 8)?)
    }
}

fn parse_mesh(bytes: &[u8], finished: bool, animated: bool) -> io::Result<Model> {
    if bytes.get(..4) != Some(b"L3D0") {
        return Err(invalid("invalid L3D mesh header"));
    }
    let directory = section(bytes, word(bytes, 16)?, word(bytes, 12)?, 4)?;
    let mut result = Vec::new();
    let mut rig = None;
    let mut inverse_binds = None;
    // Blended vertices need two joints to move one point, so the mesh is
    // then skinned in model space rather than in each joint's.
    let blended = animated && has_blends(bytes, directory)?;
    for offset in directory.chunks_exact(4) {
        let submesh = section(bytes, word(offset, 0)?, 1, 20)?;
        let flags = word(submesh, 0)?;
        // Bit 13 is collision geometry. LOD bits 1 and 7 include the highest-detail geometry.
        if flags & 0x2000 != 0 || (flags >> 29 != 0 && flags >> 29 & 1 == 0) {
            continue;
        }
        // Completed buildings use status zero. Other parts include construction
        // scaffolding and graveyard markers that are enabled during play.
        if finished && (flags >> 4) & 0x3f != 0 {
            continue;
        }
        let skinned = flags & 1 != 0;
        let (joint_count, bind_pose) = if skinned {
            let submesh_rig = villagers::Rig::from_submesh(bytes, submesh)?;
            let count = submesh_rig.len();
            if animated && !blended {
                if rig.is_none() {
                    rig = Some(submesh_rig);
                }
                (count, None)
            } else if animated {
                let bind = submesh_rig.bind_matrices(bytes, submesh)?;
                if rig.is_none() {
                    inverse_binds = Some(bind.iter().map(|m| m.inverse()).collect());
                    rig = Some(submesh_rig);
                }
                (count, Some(bind))
            } else {
                (count, Some(submesh_rig.bind_matrices(bytes, submesh)?))
            }
        } else {
            (0, None)
        };
        let primitives = section(bytes, word(submesh, 8)?, word(submesh, 4)?, 4)?;
        for offset in primitives.chunks_exact(4) {
            let primitive = section(bytes, word(offset, 0)?, 1, 48)?;
            let vertices = section(bytes, word(primitive, 20)?, word(primitive, 16)?, 32)?;
            let triangles = section(bytes, word(primitive, 28)?, word(primitive, 24)?, 6)?;
            if vertices.is_empty() || triangles.is_empty() {
                continue;
            }
            let mut positions = Vec::new();
            let mut normals = Vec::new();
            let mut uvs = Vec::new();
            for vertex in vertices.chunks_exact(32) {
                let read = |offset| word(vertex, offset).map(|bits| f32::from_bits(bits as u32));
                positions.push([read(0)?, read(4)?, -read(8)?]);
                normals.push([read(20)?, read(24)?, -read(28)?]);
                uvs.push([read(12)?, read(16)?]);
            }

            let mut indices = Vec::new();
            for triangle in triangles.chunks_exact(6) {
                let read = |index| u16::from_le_bytes([triangle[index], triangle[index + 1]]);
                // Reflecting model Z reverses triangle winding.
                indices.extend([read(0), read(4), read(2)]);
            }
            if indices
                .iter()
                .any(|&index| usize::from(index) >= positions.len())
            {
                return Err(invalid("L3D triangle index out of bounds"));
            }
            let vertex_count = positions.len();
            let mut joints = Vec::new();
            if skinned {
                let groups = section(bytes, word(primitive, 36)?, word(primitive, 32)?, 4)?;
                for group in groups.chunks_exact(4) {
                    let count = u16::from_le_bytes([group[0], group[1]]) as usize;
                    let joint = u16::from_le_bytes([group[2], group[3]]);
                    if joints.len() + count > vertex_count || usize::from(joint) >= joint_count {
                        return Err(invalid("invalid L3D vertex group"));
                    }
                    joints.extend(std::iter::repeat_n([joint, 0, 0, 0], count));
                }
                // Blends pair vertices across a joint to smooth it as it
                // bends. A mesh kept in its bind pose does not need them.
                if joints.len() != vertex_count
                    || (word(primitive, 40)? != 0 && bind_pose.is_none())
                {
                    return Err(invalid("unsupported L3D vertex weighting"));
                }
                if let Some(bind_pose) = &bind_pose {
                    for ((position, normal), [joint, ..]) in
                        positions.iter_mut().zip(&mut normals).zip(&joints)
                    {
                        let transform = bind_pose[usize::from(*joint)];
                        *position = transform
                            .transform_point3(Vec3::from_array(*position))
                            .to_array();
                        *normal = transform
                            .transform_vector3(Vec3::from_array(*normal))
                            .normalize_or_zero()
                            .to_array();
                    }
                }
            }

            let mut mesh = Mesh::new(
                PrimitiveTopology::TriangleList,
                RenderAssetUsages::RENDER_WORLD,
            )
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
            .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
            .with_inserted_indices(Indices::U16(indices));

            if skinned && (bind_pose.is_none() || blended) {
                let mut weights = vec![[1.0, 0.0, 0.0, 0.0]; vertex_count];
                if blended {
                    blend(bytes, primitive, &mut joints, &mut weights)?;
                }
                mesh.insert_attribute(
                    Mesh::ATTRIBUTE_JOINT_INDEX,
                    VertexAttributeValues::Uint16x4(joints),
                );
                mesh.insert_attribute(Mesh::ATTRIBUTE_JOINT_WEIGHT, weights);
            }

            let kind = word(primitive, 0)?;
            let skin = word(primitive, 8)? as u32;
            let skin = (skin != u32::MAX).then_some(skin);
            let tint = if skin.is_some() {
                Color::WHITE
            } else {
                Color::srgb_u8(primitive[14], primitive[13], primitive[12])
            };
            let alpha_mode = match kind {
                9 | 10 | 11 | 15 | 16 | 18 => {
                    AlphaMode::Mask((f32::from(primitive[4]) / 255.0).clamp(0.3, 0.85))
                }
                1 | 3..=8 | 12 | 13 => AlphaMode::Blend,
                _ => AlphaMode::Opaque,
            };
            result.push(ModelPart {
                mesh,
                skin,
                material: StandardMaterial {
                    base_color: tint,
                    alpha_mode,
                    cull_mode: None,
                    double_sided: true,
                    perceptual_roughness: 0.95,
                    // The original gives scenery no highlights, and a low sun
                    // would otherwise wash foliage out.
                    reflectance: 0.0,
                    ..default()
                },
            });
        }
    }
    let footprint = footprints::FootprintData::read(bytes)?;
    if result.is_empty() && footprint.is_none() {
        return Err(invalid("no visible L3D geometry"));
    }
    Ok(Model {
        parts: result,
        rig,
        inverse_binds,
        footprint,
    })
}

/// Whether any primitive blends vertices between joints.
fn has_blends(bytes: &[u8], submeshes: &[u8]) -> io::Result<bool> {
    for offset in submeshes.chunks_exact(4) {
        let submesh = section(bytes, word(offset, 0)?, 1, 20)?;
        let primitives = section(bytes, word(submesh, 8)?, word(submesh, 4)?, 4)?;
        for offset in primitives.chunks_exact(4) {
            let primitive = section(bytes, word(offset, 0)?, 1, 48)?;
            if word(submesh, 0)? & 1 != 0 && word(primitive, 40)? != 0 {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Shares blended vertices between their joint and their partner's. Each
/// record names a vertex, a second one at the same point written in another
/// joint's space, and the second joint's weight.
fn blend(
    bytes: &[u8],
    primitive: &[u8],
    joints: &mut [[u16; 4]],
    weights: &mut [[f32; 4]],
) -> io::Result<()> {
    let count = word(primitive, 40)?;
    for record in section(bytes, word(primitive, 44)?, count, 8)?.chunks_exact(8) {
        let vertex = usize::from(u16::from_le_bytes([record[0], record[1]]));
        let partner = usize::from(u16::from_le_bytes([record[2], record[3]]));
        let weight = f32::from_le_bytes(record[4..8].try_into().unwrap());
        if vertex >= joints.len() || partner >= joints.len() || !(0.0..=1.0).contains(&weight) {
            return Err(invalid("invalid L3D vertex blend"));
        }
        joints[vertex][1] = joints[partner][0];
        weights[vertex] = [1.0 - weight, weight, 0.0, 0.0];
    }
    Ok(())
}

fn read_rgba4444(pixels: &[u8], width: u32, height: u32) -> Image {
    let mut rgba = Vec::with_capacity(pixels.len() * 2);
    for pair in pixels.chunks_exact(2) {
        let value = u16::from_le_bytes([pair[0], pair[1]]);
        let channel = |shift| ((value >> shift) as u8 & 15) * 17;
        rgba.extend([channel(8), channel(4), channel(0), channel(12)]);
    }
    rgba_image(width, height, rgba)
}

fn read_texture(bytes: &[u8]) -> io::Result<Image> {
    let mut dds = b"DDS ".to_vec();
    dds.extend_from_slice(
        bytes
            .get(16..)
            .ok_or_else(|| invalid("truncated G3D texture header"))?,
    );
    let image = image::load_from_memory_with_format(&dds, image::ImageFormat::Dds)
        .map_err(io::Error::other)?
        .to_rgba8();
    Ok(rgba_image(image.width(), image.height(), image.into_raw()))
}

fn rgba_image(width: u32, height: u32, pixels: Vec<u8>) -> Image {
    let mut image = Image::new(
        Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    // The original wraps texture coordinates beyond the edge, as Direct3D
    // does by default.
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        ..ImageSamplerDescriptor::linear()
    });
    image
}

fn section(bytes: &[u8], offset: usize, count: usize, stride: usize) -> io::Result<&[u8]> {
    let end = count
        .checked_mul(stride)
        .and_then(|size| offset.checked_add(size))
        .ok_or_else(|| invalid("invalid asset section size"))?;
    bytes
        .get(offset..end)
        .ok_or_else(|| invalid("asset section extends beyond end of file"))
}

fn word(bytes: &[u8], offset: usize) -> io::Result<usize> {
    let word = section(bytes, offset, 1, 4)?;
    Ok(u32::from_le_bytes(word.try_into().unwrap()) as usize)
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abode_lookup_matches_the_tribe_as_well_as_the_building_name() {
        let mut info = vec![0; ABODE_TABLE.start + ABODE_TABLE.stride * ABODE_TABLE.count];
        for (index, tribe, mesh) in [(0, 0_u32, 10_u32), (1, 7, 20)] {
            let start = ABODE_TABLE.start + ABODE_TABLE.stride * index;
            info[start + ABODE_NAME..][..7].copy_from_slice(b"ABODE_A");
            info[start + ABODE_TRIBE..][..4].copy_from_slice(&tribe.to_le_bytes());
            info[start + ABODE_TABLE.mesh..][..4].copy_from_slice(&mesh.to_le_bytes());
        }
        let norse = abode_record(&info, "NORSE_ABODE_A").unwrap();
        let celtic = abode_record(&info, "CELTIC_ABODE_A").unwrap();
        assert_eq!(word(norse, ABODE_TABLE.mesh).unwrap(), 20);
        assert_eq!(word(celtic, ABODE_TABLE.mesh).unwrap(), 10);
        assert!(abode_record(&info, "NORSE_ABODE_B").is_err());
    }
}

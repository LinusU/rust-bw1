//! Original models for objects that scripts create while a land plays:
//! creatures, villagers, animals, challenge scrolls, rocks and the hand.

use std::{
    collections::{BTreeMap, HashMap},
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
};

use bevy::{mesh::skinning::SkinnedMeshInverseBindposes, prelude::*};

use super::{
    ABODE_TABLE, FEATURE_TABLE, Footprint, MOBILE_STATIC_TABLE, MeshDirectory, Model, Pack,
    TREE_TABLE, animals,
    creatures::{self, CreatureClips},
    invalid,
    layered::{self, Doing, Grasp, LayeredClips},
    parse_mesh, read_rgba4444, read_texture, record_name, section,
    special_statics::unpack_model,
    temple_glows,
    villagers::{self, RenderPart, Rig, WalkClip},
    word,
};

/// The creature info table, one record per creature type in script
/// subtype order.
const CREATURE_TABLE: (usize, usize) = (48_840, 900);
/// Each creature type's body, named by its info record. The original
/// program pairs them; the files are in `Data/CreatureMesh`.
const CREATURE_MESHES: [(&str, &str); 17] = [
    ("Ape creature", "C_Ape_Boned_Base.L3D"),
    ("Cow creature", "C_Cow_Boned.l3d"),
    ("Tiger creature", "A_Tiger2_Base.l3d"),
    ("Leopard creature", "C_leopard_base.l3d"),
    ("Wolf creature", "C_wolf_base.l3d"),
    ("Lion creature", "C_Lion_base.l3d"),
    ("Horse creature", "A_horse_boned.l3d"),
    ("Tortoise creature", "C_Tortoise_Base.l3d"),
    ("Zebra creature", "C_zebra_base.l3d"),
    ("Bear creature", "A_Bear_Boned_base.L3D"),
    ("Polar bear creature", "C_Polar_Bear_Base.L3D"),
    ("Nice sheep creature", "C_Sheep_Base.l3d"),
    ("Chimp creature", "C_CHIMP_base.l3d"),
    ("Ogre creature", "A_Greek_Boned_base.L3D"),
    ("Mandrill creature", "C_mandrill_boned_base.l3d"),
    ("Rhino creature", "C_rhino_base.l3d"),
    ("Gorilla creature", "C_gorilla_boned_base.l3d"),
];
const VILLAGER_TABLE: (usize, usize) = (141_208, 916);
const VILLAGER_COUNT: usize = 84;
const VILLAGER_MESH: usize = 504;
const VILLAGER_CHILD_MESH: usize = 492;
const VILLAGER_WALK: usize = 480;
const ANIMAL_TABLE: (usize, usize) = (27_140, 700);
const ANIMAL_COUNT: usize = 31;
const ANIMAL_MESH: usize = 484;
const ABODE_MESH: usize = 324;
/// Embedded L3D skins are 256 by 256 RGBA4444 images after a 4-byte id.
const SKIN_SIDE: usize = 256;

/// What a script object looks like.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Look {
    Creature(usize),
    Hand,
    /// A villager: table index and whether it is a child.
    Villager(usize, bool),
    Animal(usize),
    MobileStatic(usize),
    Feature(usize),
    Abode(usize),
    /// A challenge scroll of the given highlight type.
    Scroll(i32),
    Tree(usize),
    /// A reward chest.
    Reward,
    /// A mesh named in `Data/AllMeshes.h`.
    Named(&'static str),
    /// The good advisor spirit, or else the evil one.
    Advisor(bool),
    /// A standalone L3D file, by its path under `Data`.
    File(&'static str),
}

struct Loaded {
    parts: Vec<RenderPart>,
    rig: Option<Rig>,
    mesh: usize,
    walk: Option<WalkClip>,
    footprint: Option<Footprint>,
    /// Layered clips, what the model does at first, and its inverse bind
    /// poses if its mesh needs them.
    layered: Option<(
        Arc<LayeredClips>,
        Doing,
        Option<Handle<SkinnedMeshInverseBindposes>>,
    )>,
    /// A creature's clips, and its inverse bind poses if its mesh needs them.
    creature: Option<(
        Arc<CreatureClips>,
        Option<Handle<SkinnedMeshInverseBindposes>>,
    )>,
}

/// Loads original models on first use and spawns them.
#[derive(Resource)]
pub struct ModelLibrary {
    install: PathBuf,
    info: Vec<u8>,
    meshes: Vec<u8>,
    names: HashMap<String, usize>,
    villager_clips: villagers::VillagerAnimations,
    animal_clips: animals::AnimalAnimations,
    loaded: HashMap<Look, Option<Loaded>>,
    identity_binds: BTreeMap<usize, Handle<SkinnedMeshInverseBindposes>>,
    creature_shadow: Option<Footprint>,
}

/// How far a creature's shadow reaches from its middle, in its model's units.
const CREATURE_SHADOW: f32 = 44.0;

impl ModelLibrary {
    pub fn read(install: &Path) -> io::Result<Self> {
        let info_bytes = fs::read(install.join("Scripts/info.dat"))?;
        let info = Pack::read(&info_bytes)?.get(b"Info")?.to_vec();
        for (index, (name, _)) in CREATURE_MESHES.iter().enumerate() {
            if record_name(record(&info, CREATURE_TABLE, index)?)? != *name {
                return Err(invalid("unsupported Scripts/info.dat creature table"));
            }
        }
        let header = fs::read_to_string(install.join("Data/AllMeshes.h"))?;
        Ok(Self {
            install: install.to_owned(),
            info,
            meshes: fs::read(install.join("Data/AllMeshes.g3d"))?,
            names: mesh_names(&header),
            villager_clips: villagers::VillagerAnimations::read(install)?,
            animal_clips: animals::AnimalAnimations::read(install)?,
            loaded: HashMap::new(),
            identity_binds: BTreeMap::new(),
            creature_shadow: None,
        })
    }

    /// Spawns `look` at `transform`. Returns `None` when the installation
    /// has no model for it.
    pub fn spawn(
        &mut self,
        look: Look,
        transform: Transform,
        commands: &mut Commands,
        assets: &mut ModelAssets,
    ) -> Option<Entity> {
        if !self.loaded.contains_key(&look) {
            let loaded = self
                .load(look, assets)
                .map_err(|error| eprintln!("No model for {look:?}: {error}"))
                .ok();
            self.loaded.insert(look, loaded);
        }
        let loaded = self.loaded.get(&look)?.as_ref()?;
        let Some(rig) = &loaded.rig else {
            let entity = commands
                .spawn((transform, Visibility::default()))
                .with_children(|object| {
                    for (mesh, material) in &loaded.parts {
                        object.spawn((Mesh3d(mesh.clone()), MeshMaterial3d(material.clone())));
                    }
                })
                .id();
            if let Some(footprint) = &loaded.footprint {
                commands.entity(entity).insert(footprint.clone());
            }
            return Some(entity);
        };
        let binds = self
            .identity_binds
            .entry(rig.len())
            .or_insert_with(|| {
                assets
                    .inverse_binds
                    .add(SkinnedMeshInverseBindposes::from(vec![
                        Mat4::IDENTITY;
                        rig.len()
                    ]))
            })
            .clone();
        if let Some((clips, doing, own)) = &loaded.layered {
            return Some(layered::spawn(
                commands,
                transform,
                clips.clone(),
                *doing,
                (rig, &loaded.parts),
                own.clone().unwrap_or(binds),
            ));
        }
        if let Some((clips, own)) = &loaded.creature {
            let creature = creatures::spawn(
                commands,
                transform,
                clips.clone(),
                (rig, &loaded.parts),
                own.clone().unwrap_or(binds),
            );
            let shadow = self.creature_shadow.get_or_insert_with(|| {
                Footprint::shadow(CREATURE_SHADOW, assets.images, assets.materials)
            });
            commands.entity(creature).insert(shadow.clone());
            return Some(creature);
        }
        Some(match loaded.walk {
            Some(walk) => villagers::spawn(
                commands,
                transform,
                walk,
                (rig, &loaded.parts),
                &self.villager_clips,
                binds,
            ),
            None => animals::spawn(
                commands,
                transform,
                loaded.mesh,
                (rig, &loaded.parts),
                &self.animal_clips,
                binds,
            ),
        })
    }

    /// Spawns the inside of the player's temple: the main hall, its floor
    /// and its pool. The walls carry their own lighting, so the hall is
    /// drawn unlit.
    pub fn spawn_temple(
        &self,
        transform: Transform,
        commands: &mut Commands,
        assets: &mut ModelAssets,
    ) -> io::Result<Entity> {
        let folder = self.install.join("Data/Citadel/engine");
        let mut parts = Vec::new();
        for file in ["main_l3d.zzz", "mainfloor_l3d.zzz", "mainwater_l3d.zzz"] {
            let bytes = unpack_model(&fs::read(folder.join(file))?)?;
            let mut model = parse_mesh(&bytes, false, false)?;
            for part in &mut model.parts {
                part.material.unlit = true;
            }
            temple_glows::light_hall(
                &self.install,
                model.parts.iter_mut().map(|part| &mut part.mesh),
            )?;
            parts.extend(
                self.upload(model, &embedded_skins(&bytes)?, assets, usize::MAX, None)
                    .parts,
            );
        }
        let hall = commands
            .spawn((transform, Visibility::default()))
            .with_children(|hall| {
                for (mesh, material) in parts {
                    hall.spawn((Mesh3d(mesh), MeshMaterial3d(material)));
                }
            })
            .id();
        temple_glows::spawn(
            &self.install,
            commands,
            hall,
            assets.meshes,
            assets.materials,
            assets.images,
        )?;
        Ok(hall)
    }

    /// The camera's way into the temple: positions and focus points in the
    /// hall's frame, one every `seconds`.
    pub fn temple_entrance(&self) -> io::Result<(Vec<(Vec3, Vec3)>, f32)> {
        let bytes = fs::read(self.install.join("Data/Citadel/engine/main.cam"))?;
        let millis = word(&bytes, 4)?;
        let count = word(&bytes, 8)?;
        let frames = section(&bytes, 12, count, 24)?;
        let poses = frames
            .chunks_exact(24)
            .map(|frame| {
                let float = |at: usize| f32::from_le_bytes(frame[at..at + 4].try_into().unwrap());
                (
                    Vec3::new(float(0), float(4), -float(8)),
                    Vec3::new(float(12), float(16), -float(20)),
                )
            })
            .collect::<Vec<_>>();
        if poses.is_empty() {
            return Err(invalid("empty temple camera path"));
        }
        Ok((poses, millis as f32 / 1000.0 / count as f32))
    }

    fn load(&self, look: Look, assets: &mut ModelAssets) -> io::Result<Loaded> {
        let standalone = |path: &str| -> io::Result<(Model, BTreeMap<u32, Image>)> {
            let bytes = fs::read(self.install.join("Data").join(path))?;
            Ok((parse_mesh(&bytes, false, false)?, embedded_skins(&bytes)?))
        };
        let mut walk = None;
        let mut animated = false;
        let mesh = match look {
            Look::Creature(index) => {
                let (_, file) = CREATURE_MESHES
                    .get(index)
                    .ok_or_else(|| invalid("unknown creature type"))?;
                let bytes = fs::read(self.install.join("Data/CreatureMesh").join(file))?;
                let skins = embedded_skins(&bytes)?;
                let model = parse_mesh(&bytes, false, true)?;
                let binds = model.inverse_binds.clone().map(|binds| {
                    assets
                        .inverse_binds
                        .add(SkinnedMeshInverseBindposes::from(binds))
                });
                let clips = model
                    .rig
                    .as_ref()
                    .ok_or_else(|| invalid("creature without a skeleton"))
                    .and_then(|rig| CreatureClips::read(&self.install, index, rig));
                return Ok(match clips {
                    Ok(clips) => Loaded {
                        creature: Some((Arc::new(clips), binds)),
                        ..self.upload(model, &skins, assets, usize::MAX, None)
                    },
                    Err(error) => {
                        eprintln!("{file} stands still: {error}");
                        let model = parse_mesh(&bytes, false, false)?;
                        self.upload(model, &skins, assets, usize::MAX, None)
                    }
                });
            }
            Look::Hand => {
                let path = "Data/CreatureMesh/Hand_Boned_Base2.l3d";
                let bytes = fs::read(self.install.join(path))?;
                let skins = embedded_skins(&bytes)?;
                let model = parse_mesh(&bytes, false, true)?;
                let binds = model.inverse_binds.clone().map(|binds| {
                    assets
                        .inverse_binds
                        .add(SkinnedMeshInverseBindposes::from(binds))
                });
                let clips = model
                    .rig
                    .as_ref()
                    .ok_or_else(|| invalid("hand without a skeleton"))
                    .and_then(|rig| LayeredClips::read_hand(&self.install, rig))?;
                return Ok(Loaded {
                    layered: Some((Arc::new(clips), Doing::Hand(Grasp::Open), binds)),
                    ..self.upload(model, &skins, assets, usize::MAX, None)
                });
            }
            Look::Reward => {
                let (model, skins) = standalone("Misc/coffre.l3d")?;
                return Ok(self.upload(model, &skins, assets, usize::MAX, None));
            }
            Look::Advisor(good) => {
                let name = if good { "markgood.hd" } else { "markevil.hd" };
                let file = fs::read(self.install.join("Data/HelpSprite").join(name))?;
                // The mesh lies within a file of its animations.
                let start = file
                    .windows(4)
                    .position(|tag| tag == b"L3D0")
                    .ok_or_else(|| invalid("advisor without a mesh"))?;
                let bytes = &file[start..];
                let mut model = parse_mesh(bytes, false, true)?;
                // Their own light, whatever the time of day.
                for part in &mut model.parts {
                    part.material.unlit = true;
                    // The evil one's body is marked as blended, but must
                    // still hide what is behind it, as its lips do the
                    // inside of its mouth.
                    if part.material.alpha_mode == AlphaMode::Blend {
                        part.material.alpha_mode = AlphaMode::Mask(0.5);
                    }
                }
                let binds = model.inverse_binds.clone().map(|binds| {
                    assets
                        .inverse_binds
                        .add(SkinnedMeshInverseBindposes::from(binds))
                });
                let clips = model
                    .rig
                    .as_ref()
                    .ok_or_else(|| invalid("advisor without a skeleton"))
                    .and_then(|rig| LayeredClips::read(&file, rig))?;
                return Ok(Loaded {
                    layered: Some((Arc::new(clips), Doing::Spirit { speaking: false }, binds)),
                    ..self.upload(model, &embedded_skins(bytes)?, assets, usize::MAX, None)
                });
            }
            Look::File(path) => {
                let (model, skins) = standalone(path)?;
                return Ok(self.upload(model, &skins, assets, usize::MAX, None));
            }
            Look::Tree(index) => word(TREE_TABLE.record(&self.info, index)?, TREE_TABLE.mesh)?,
            Look::Named(name) => *self
                .names
                .get(name)
                .ok_or_else(|| invalid(format!("Data/AllMeshes.h has no {name}")))?,
            Look::Villager(index, child) => {
                if index >= VILLAGER_COUNT {
                    return Err(invalid("unknown villager type"));
                }
                let record = record(&self.info, VILLAGER_TABLE, index)?;
                walk = Some(match word(record, VILLAGER_WALK)? {
                    1 => WalkClip::Woman,
                    _ => WalkClip::Man,
                });
                animated = true;
                word(
                    record,
                    if child {
                        VILLAGER_CHILD_MESH
                    } else {
                        VILLAGER_MESH
                    },
                )?
            }
            Look::Animal(index) => {
                if index >= ANIMAL_COUNT {
                    return Err(invalid("unknown animal type"));
                }
                let mesh = word(record(&self.info, ANIMAL_TABLE, index)?, ANIMAL_MESH)?;
                animated = self.animal_clips.has_model(mesh);
                mesh
            }
            Look::MobileStatic(index) => word(
                MOBILE_STATIC_TABLE.record(&self.info, index)?,
                MOBILE_STATIC_TABLE.mesh,
            )?,
            Look::Feature(index) => {
                word(FEATURE_TABLE.record(&self.info, index)?, FEATURE_TABLE.mesh)?
            }
            Look::Abode(index) => word(
                section(
                    &self.info,
                    ABODE_TABLE.start + index * ABODE_TABLE.stride,
                    1,
                    ABODE_TABLE.stride,
                )?,
                ABODE_MESH,
            )?,
            Look::Scroll(kind) => {
                let name = match kind {
                    1 => "MSH_I_MINISCROLL_BRONZE",
                    2 => "MSH_I_MINISCROLL_SILVER",
                    3 => "MSH_I_MINISCROLL_GOLD",
                    _ => "MSH_I_MINISCROLL",
                };
                *self
                    .names
                    .get(name)
                    .ok_or_else(|| invalid(format!("Data/AllMeshes.h has no {name}")))?
            }
        };
        let pack = Pack::read(&self.meshes)?;
        let bytes = MeshDirectory::read(&pack)?.model(mesh)?;
        let finished = matches!(look, Look::Abode(_));
        let mut model = parse_mesh(bytes, finished, animated)?;
        let fits = model.rig.as_ref().is_some_and(|rig| match walk {
            Some(_) => self.villager_clips.matches_rig(rig),
            None => self.animal_clips.matches_rig(mesh, rig),
        });
        if animated && !fits {
            model = parse_mesh(bytes, finished, false)?;
            walk = None;
        }
        let mut skins = BTreeMap::new();
        for skin in model.parts.iter().filter_map(|part| part.skin) {
            if let std::collections::btree_map::Entry::Vacant(entry) = skins.entry(skin) {
                entry.insert(read_texture(pack.get(format!("{skin:x}").as_bytes())?)?);
            }
        }
        Ok(self.upload(model, &skins, assets, mesh, walk))
    }

    fn upload(
        &self,
        model: Model,
        skins: &BTreeMap<u32, Image>,
        assets: &mut ModelAssets,
        mesh: usize,
        walk: Option<WalkClip>,
    ) -> Loaded {
        let textures: BTreeMap<_, _> = skins
            .iter()
            .map(|(id, image)| (*id, assets.images.add(image.clone())))
            .collect();
        let parts = model
            .parts
            .into_iter()
            .map(|mut part| {
                part.material.base_color_texture =
                    part.skin.and_then(|skin| textures.get(&skin).cloned());
                (
                    assets.meshes.add(part.mesh),
                    assets.materials.add(part.material),
                )
            })
            .collect();
        let footprint = model
            .footprint
            .map(|footprint| footprint.upload(assets.images, assets.materials));
        Loaded {
            layered: None,
            creature: None,
            footprint,
            parts,
            walk: walk.filter(|_| model.rig.is_some()),
            rig: model.rig,
            mesh,
        }
    }
}

/// The asset stores a model is uploaded into.
pub struct ModelAssets<'a> {
    pub meshes: &'a mut Assets<Mesh>,
    pub materials: &'a mut Assets<StandardMaterial>,
    pub images: &'a mut Assets<Image>,
    pub inverse_binds: &'a mut Assets<SkinnedMeshInverseBindposes>,
}

fn record(info: &[u8], (start, stride): (usize, usize), index: usize) -> io::Result<&[u8]> {
    section(info, start + index * stride, 1, stride)
}

/// Mesh ids by name, from lines such as `MSH_O_ARK = 339,` in
/// `Data/AllMeshes.h`.
fn mesh_names(header: &str) -> HashMap<String, usize> {
    header
        .lines()
        .filter_map(|line| {
            let (name, rest) = line.trim().split_once('=')?;
            let value = rest.trim().split(',').next()?.trim().parse().ok()?;
            Some((name.trim().to_owned(), value))
        })
        .collect()
}

/// The skins a standalone L3D file carries after its mesh data.
fn embedded_skins(bytes: &[u8]) -> io::Result<BTreeMap<u32, Image>> {
    let count = word(bytes, 56)?;
    let offsets = section(bytes, word(bytes, 60)?, count, 4)?;
    let mut skins = BTreeMap::new();
    for offset in offsets.chunks_exact(4) {
        let skin = section(bytes, word(offset, 0)?, 1, 4 + SKIN_SIDE * SKIN_SIDE * 2)?;
        skins.insert(
            word(skin, 0)? as u32,
            read_rgba4444(&skin[4..], SKIN_SIDE as u32, SKIN_SIDE as u32),
        );
    }
    Ok(skins)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_mesh_ids_from_the_header() {
        let names = mesh_names(
            "enum {\n    MSH_O_ARK                               =  339,\t//\t\n    ANM_INVALID = -1,\n}",
        );
        assert_eq!(names.get("MSH_O_ARK"), Some(&339));
        assert!(!names.contains_key("ANM_INVALID"));
    }
}

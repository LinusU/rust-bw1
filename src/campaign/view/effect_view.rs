//! Draws the campaign's running effects with the particle systems from
//! `Data/Spells/ZSpellFiles`.
//!
//! Sprites and light maps are batched into one mesh per texture and blend
//! mode, rebuilt every frame from the effects' atoms.

use std::collections::HashMap;

use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::NoFrustumCulling,
    image::{ImageSampler, ImageSamplerDescriptor},
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

use super::{Game, LandEntity};
use crate::{
    campaign::{effects, world::ObjectType},
    land_props::{Look as ModelLook, ModelAssets, ModelLibrary},
    land_view::world_position,
    spell_effects::{Chain, Draw, Effect, EffectLibrary, Look, read_texture},
};

/// Side of a light map texel on the land, in game units.
const LIGHT_MAP_CELL: f32 = 10.0;
/// How much of a light map's colour is added to the land; the original
/// adds it into the land's lighting, which its texture then darkens.
const LIGHT_MAP_STRENGTH: f32 = 0.5;
/// How far above the land light maps are drawn, to stay out of it.
const LIGHT_MAP_LIFT: f32 = 1.0;
/// How much of an effect's past a newly shown effect catches up on.
const CATCH_UP: f32 = 3.0;
/// The step it catches up in.
const CATCH_UP_STEP: f32 = 0.1;
/// The radius the shield dome's model has at its own size.
const DOME_RADIUS: f32 = 59.4;
/// The sheet of soft puffs clouds are made of, and how many make one.
const PUFFS: &str = ".\\Data\\Textures\\smoke.raw";
const PUFF_COUNT: u32 = 14;
/// Sprites per row and column of a sprite sheet.
const SHEET_CELLS: f32 = 8.0;

/// Where an effect comes from: a world effect, or a scroll's glints.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Source {
    World(u64),
    Glints(u32),
    /// A miracle the hand holds, by its object.
    Held(u32),
}

/// One batch of quads drawn with the same texture and blend.
#[derive(Clone, PartialEq, Eq, Hash)]
struct BatchKey {
    texture: String,
    additive: bool,
}

#[derive(Resource)]
pub(super) struct EffectView {
    library: EffectLibrary,
    running: HashMap<Source, Effect>,
    materials: HashMap<BatchKey, Option<Handle<StandardMaterial>>>,
    batches: HashMap<BatchKey, (Entity, Handle<Mesh>)>,
    /// Model atoms on show, by effect and atom.
    models: HashMap<(Source, u64), Entity>,
    /// Model names from effect files, kept for the model library's keys.
    model_names: HashMap<String, ModelLook>,
    last_time: f64,
    land: String,
}

impl EffectView {
    pub(super) fn new(install: &std::path::Path) -> Self {
        Self {
            library: EffectLibrary::new(install),
            running: HashMap::new(),
            materials: HashMap::new(),
            batches: HashMap::new(),
            models: HashMap::new(),
            model_names: HashMap::new(),
            last_time: 0.0,
            land: String::new(),
        }
    }
}

/// The glints a challenge scroll of highlight type `kind` shows.
fn glints(kind: i32) -> &'static str {
    match kind {
        3 => "SF_ScriptHighlightGlintsGold",
        2 => "SF_ScriptHighlightGlintsSilver",
        _ => "SF_ScriptHighlightGlintsBronze",
    }
}

fn material(
    game: &Game,
    key: &BatchKey,
    images: &mut Assets<Image>,
    materials: &mut Assets<StandardMaterial>,
) -> Option<Handle<StandardMaterial>> {
    let (side, mut pixels) = match read_texture(&game.install, &key.texture) {
        Ok(texture) => texture,
        Err(error) => {
            eprintln!("Effect texture unavailable: {error}");
            return None;
        }
    };
    if key.additive {
        // Added light keeps only what the alpha lets through.
        for pixel in pixels.chunks_exact_mut(4) {
            let alpha = pixel[3] as u32;
            for channel in &mut pixel[..3] {
                *channel = (*channel as u32 * alpha / 255) as u8;
            }
            pixel[3] = 255;
        }
    }
    let mut image = Image::new(
        Extent3d {
            width: side,
            height: side,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor::linear());
    Some(materials.add(StandardMaterial {
        base_color_texture: Some(images.add(image)),
        unlit: true,
        double_sided: true,
        cull_mode: None,
        alpha_mode: if key.additive {
            AlphaMode::Add
        } else {
            AlphaMode::Blend
        },
        ..default()
    }))
}

#[derive(Default)]
struct Quads {
    positions: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
}

impl Quads {
    fn push(&mut self, corners: [Vec3; 4], uv: Rect, color: [f32; 4]) {
        let base = self.positions.len() as u32;
        self.positions.extend(corners.map(|c| c.to_array()));
        self.uvs.extend([
            [uv.min.x, uv.max.y],
            [uv.max.x, uv.max.y],
            [uv.max.x, uv.min.y],
            [uv.min.x, uv.min.y],
        ]);
        self.colors.extend([color; 4]);
        self.indices
            .extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    /// A grid of `cells` × `cells` quads, its corners placed by `at` from
    /// texture coordinates.
    fn push_grid(&mut self, cells: u32, at: impl Fn(f32, f32) -> Vec3, color: [f32; 4]) {
        let base = self.positions.len() as u32;
        let side = cells + 1;
        for j in 0..side {
            for i in 0..side {
                let (u, v) = (i as f32 / cells as f32, j as f32 / cells as f32);
                self.positions.push(at(u, v).to_array());
                self.uvs.push([u, v]);
                self.colors.push(color);
            }
        }
        for j in 0..cells {
            for i in 0..cells {
                let a = base + j * side + i;
                self.indices
                    .extend([a, a + 1, a + side + 1, a, a + side + 1, a + side]);
            }
        }
    }

    fn mesh(self) -> Mesh {
        let normals = vec![[0.0, 1.0, 0.0]; self.positions.len()];
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.colors)
        .with_inserted_indices(Indices::U32(self.indices))
    }
}

/// Adds one atom's quad to its batch.
fn add_quad(
    draw: &Draw,
    camera: &GlobalTransform,
    ground: &dyn Fn(f32, f32) -> f32,
    batches: &mut HashMap<BatchKey, Quads>,
) {
    let color = draw.color;
    let (key, corners, uv) = match draw.look {
        Look::Sprite {
            texture,
            first,
            frames,
            per_row,
            additive,
            stretch,
            on_base,
            upright,
            ..
        } => {
            let cell = first + draw.frame.min(frames.saturating_sub(1));
            let (column, row) = ((cell % per_row) as f32, (cell / per_row) as f32);
            let step = 1.0 / SHEET_CELLS;
            let uv = Rect::new(
                column * step,
                row * step,
                (column + 1.0) * step,
                (row + 1.0) * step,
            );
            let centre = world_position(draw.position.to_array());
            let right = camera.right() * draw.size * 0.5;
            let vertical = if *upright {
                Vec3::Y
            } else {
                camera.up().as_vec3()
            };
            let up = vertical * draw.size * 0.5 * stretch;
            let centre = if *on_base { centre + up } else { centre };
            (
                BatchKey {
                    texture: texture.clone(),
                    additive: *additive,
                },
                [
                    centre - right - up,
                    centre + right - up,
                    centre + right + up,
                    centre - right + up,
                ],
                uv,
            )
        }
        Look::LightMap { texture, pitch } => {
            let span = *pitch as f32 * LIGHT_MAP_CELL * draw.size;
            let fade = draw.color[3] * LIGHT_MAP_STRENGTH;
            let color = [color[0] * fade, color[1] * fade, color[2] * fade, 1.0];
            let corner = draw.position - Vec3::new(span, 0.0, span) * 0.5;
            batches
                .entry(BatchKey {
                    texture: texture.clone(),
                    additive: true,
                })
                .or_default()
                .push_grid(
                    // Finer than the land's cells, to follow its slopes.
                    (*pitch * 4).min(64),
                    |u, v| {
                        let (x, z) = (corner.x + u * span, corner.z + v * span);
                        world_position([x, ground(x, z) + LIGHT_MAP_LIFT, z])
                    },
                    color,
                );
            return;
        }
        Look::Mist { pitch, ratio } => {
            let centre = world_position(draw.position.to_array());
            let half = Vec3::new(1.0, 1.0 / ratio, 1.0) * (*pitch * draw.size);
            let quads = batches
                .entry(BatchKey {
                    texture: PUFFS.into(),
                    additive: false,
                })
                .or_default();
            for puff in 0..PUFF_COUNT {
                // Spread evenly over a flattened ball.
                let turn = puff as f32 * 2.399963 + draw.id as f32;
                let level = (puff as f32 + 0.5) / PUFF_COUNT as f32 * 2.0 - 1.0;
                let round = (1.0 - level * level).sqrt();
                let place = Vec3::new(turn.cos() * round, level, turn.sin() * round);
                let at = centre + place * half * 0.7;
                let right = camera.right() * half.x * 0.5;
                let up = camera.up() * half.x * 0.35;
                let cell = Vec2::new((puff % 8) as f32, (puff / 8 % 2) as f32) / SHEET_CELLS;
                quads.push(
                    [
                        at - right - up,
                        at + right - up,
                        at + right + up,
                        at - right + up,
                    ],
                    Rect::from_corners(cell, cell + Vec2::splat(1.0 / SHEET_CELLS)),
                    color,
                );
            }
            return;
        }
        Look::Mesh { .. } | Look::Chain { .. } | Look::None => return,
    };
    batches.entry(key).or_default().push(corners, uv, color);
}

/// Adds a ribbon, turned to face the camera, to its batch.
fn add_chain(chain: &Chain, camera: &GlobalTransform, batches: &mut HashMap<BatchKey, Quads>) {
    let Look::Chain {
        texture,
        frame,
        tiles,
        additive,
    } = chain.look
    else {
        return;
    };
    let quads = batches
        .entry(BatchKey {
            texture: texture.clone(),
            additive: *additive,
        })
        .or_default();
    let points: Vec<Vec3> = chain
        .points
        .iter()
        .map(|p| world_position(p.to_array()))
        .collect();
    let eye = camera.translation();
    let edge: Vec<Vec3> = (0..points.len())
        .map(|i| {
            let along = points[(i + 1).min(points.len() - 1)] - points[i.saturating_sub(1)];
            along.cross(eye - points[i]).normalize_or_zero() * chain.width * 0.5
        })
        .collect();
    let step = tiles / (points.len() - 1) as f32;
    // Which of the frames side by side this ribbon shows.
    let left = chain.variant as f32 * frame.x;
    for i in 0..points.len() - 1 {
        // The sheet is not repeated by the sampler, so each segment keeps
        // within one repeat.
        let start = (chain.scroll + i as f32 * step).rem_euclid(1.0);
        let end = (start + step).min(1.0);
        let corners = [
            points[i] - edge[i],
            points[i] + edge[i],
            points[i + 1] + edge[i + 1],
            points[i + 1] - edge[i + 1],
        ];
        let uv = Rect::new(left, start * frame.y, left + frame.x, end * frame.y);
        quads.push(corners, uv, chain.color);
    }
}

/// The model library's name for an effect file's model: a mesh name from
/// `Data/AllMeshes.h`, or a path such as `.\Data\Spells\Meshes\x.l3d`.
fn model_look(names: &mut HashMap<String, ModelLook>, name: &str) -> ModelLook {
    if let Some(look) = names.get(name) {
        return *look;
    }
    let path = name.replace('\\', "/");
    let path = path.trim_start_matches("./");
    let look = match path.get(..5) {
        Some(prefix) if prefix.eq_ignore_ascii_case("data/") => {
            ModelLook::File(Box::leak(path[5..].to_owned().into_boxed_str()))
        }
        _ => ModelLook::Named(Box::leak(name.to_owned().into_boxed_str())),
    };
    names.insert(name.to_owned(), look);
    look
}

/// A model atom to show this frame.
struct ShownModel {
    source: Source,
    id: u64,
    name: String,
    position: Vec3,
    size: f32,
    facing: Option<Vec3>,
    tint: Tint,
}

/// How a model atom's surface differs from its model's.
#[derive(Component, Clone, Copy, PartialEq)]
pub(super) struct Tint {
    alpha: f32,
    additive: bool,
    /// How far its texture has slid.
    slid: Vec2,
}

impl Tint {
    fn changes_nothing(self) -> bool {
        self.alpha >= 1.0 && !self.additive && self.slid == Vec2::ZERO
    }
}

/// A material a tinted model has to itself.
#[derive(Component)]
pub(super) struct OwnMaterial {
    /// The model's alpha, before the tint.
    alpha: f32,
}

/// Gives tinted model atoms their own materials and keeps them up to date.
pub(super) fn tint_models(
    mut commands: Commands,
    tinted: Query<(Entity, &Tint)>,
    children: Query<&Children>,
    mut parts: Query<(
        &mut MeshMaterial3d<StandardMaterial>,
        Option<&OwnMaterial>,
        Has<bevy::light::NotShadowCaster>,
    )>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    for (root, tint) in &tinted {
        for part in std::iter::once(root).chain(children.iter_descendants(root)) {
            let Ok((mut handle, own, shadowless)) = parts.get_mut(part) else {
                continue;
            };
            // An effect's models are light and vapour: they throw no shadow.
            if !shadowless {
                commands.entity(part).insert(bevy::light::NotShadowCaster);
            }
            let base = match own {
                Some(own) => own.alpha,
                None if tint.changes_nothing() => continue,
                None => {
                    let Some(mut copy) = materials.get(&handle.0).cloned() else {
                        continue;
                    };
                    let alpha = copy.base_color.alpha();
                    copy.alpha_mode = if tint.additive {
                        AlphaMode::Add
                    } else {
                        AlphaMode::Blend
                    };
                    copy.unlit = true;
                    handle.0 = materials.add(copy);
                    commands.entity(part).insert(OwnMaterial { alpha });
                    alpha
                }
            };
            if let Some(mut material) = materials.get_mut(&handle.0) {
                let alpha = base * tint.alpha;
                // Added light fades by dimming, as it has no cover to lose.
                material.base_color = if tint.additive {
                    Color::linear_rgb(alpha, alpha, alpha)
                } else {
                    material.base_color.with_alpha(alpha)
                };
                material.uv_transform = bevy::math::Affine2::from_translation(tint.slid);
            }
        }
    }
}

/// Shows the effects' model atoms, spawning the new ones and dropping
/// those that are gone.
fn place_models(
    commands: &mut Commands,
    view: &mut EffectView,
    shown: Vec<ShownModel>,
    mut library: Option<&mut ModelLibrary>,
    assets: &mut ModelAssets,
    placed: &mut Query<&mut Transform, Without<Camera3d>>,
) {
    let mut keep = std::collections::HashSet::new();
    for model in shown {
        let ShownModel {
            source,
            id,
            name,
            position,
            size,
            facing,
            tint,
        } = model;
        keep.insert((source, id));
        let mut transform = Transform::from_translation(world_position(position.to_array()))
            .with_scale(Vec3::splat(size.max(0.0)));
        if let Some(out) = facing {
            let out = world_position(out.to_array()).normalize_or(Vec3::Y);
            transform.rotation = Quat::from_rotation_arc(Vec3::Y, out);
        }
        if let Some(entity) = view.models.get(&(source, id)) {
            if let Ok(mut placed) = placed.get_mut(*entity) {
                *placed = transform;
                commands.entity(*entity).insert(tint);
            }
            continue;
        }
        let look = model_look(&mut view.model_names, &name);
        let entity = library
            .as_deref_mut()
            .and_then(|library| library.spawn(look, transform, commands, assets))
            .unwrap_or(Entity::PLACEHOLDER);
        if entity != Entity::PLACEHOLDER {
            commands.entity(entity).insert((LandEntity, tint));
        }
        view.models.insert((source, id), entity);
    }
    view.models.retain(|key, entity| {
        let alive = keep.contains(key);
        if !alive && *entity != Entity::PLACEHOLDER {
            commands.entity(*entity).despawn();
        }
        alive
    });
}

/// Runs the world's effects and the scrolls' glints, then rebuilds the
/// batches they draw.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_effects(
    mut commands: Commands,
    game: Res<Game>,
    mut view: ResMut<EffectView>,
    camera: Query<&GlobalTransform, With<Camera3d>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
    mut library: Option<ResMut<ModelLibrary>>,
    mut inverse_binds: ResMut<Assets<bevy::mesh::skinning::SkinnedMeshInverseBindposes>>,
    mut placed: Query<&mut Transform, Without<Camera3d>>,
) {
    let world = game.campaign.world();
    let view = &mut *view;
    if view.land != world.land_name {
        // Batches belong to the land and went with it.
        view.land = world.land_name.clone();
        view.running.clear();
        view.batches.clear();
        view.models.clear();
    }
    let seconds = ((world.time - view.last_time) as f32).clamp(0.0, 0.25);
    view.last_time = world.time;

    let strengths: HashMap<Source, f32> = world
        .effects
        .iter()
        .map(|e| (Source::World(e.serial), e.magnitude))
        .collect();
    // Effects come and go with the world's list and the scrolls on the land.
    let sources: HashMap<Source, Vec3> = world
        .effects
        .iter()
        .filter_map(|e| Some((Source::World(e.serial), e.from?)))
        .collect();
    let mut wanted: HashMap<Source, (&str, Vec3, Option<f32>, f32)> = world
        .effects
        .iter()
        .map(|e| {
            (
                Source::World(e.serial),
                (
                    e.file,
                    e.position,
                    // How long ago it closed down.
                    (world.time >= e.until).then(|| (world.time - e.until) as f32),
                    (world.time - e.started) as f32,
                ),
            )
        })
        .collect();
    for object in world.objects.values() {
        // The white light about a vortex.
        if object.kind == ObjectType::Vortex && object.alive {
            wanted.insert(
                Source::Glints(object.id),
                (
                    "SF_LandscapeVortexLightMap",
                    object.position,
                    None,
                    CATCH_UP,
                ),
            );
        }
        if object.kind == ObjectType::Highlight && object.alive {
            let kind = object
                .highlight
                .map_or(object.subtype, |highlight| highlight.kind);
            wanted.insert(
                Source::Glints(object.id),
                (glints(kind), object.position, None, CATCH_UP),
            );
        }
    }
    if let Some(held) = world.hand.held.and_then(|id| world.get(id))
        && held.kind == ObjectType::OneShotSpell
        && let Some(file) = effects::miracle_in_hand(held.subtype)
    {
        wanted.insert(
            Source::Held(held.id),
            (file, world.hand.position, None, CATCH_UP),
        );
    }
    view.running.retain(|source, _| wanted.contains_key(source));
    let ground = |x: f32, z: f32| world.height(x, z);
    for (source, (file, position, closing, age)) in &wanted {
        if !view.running.contains_key(source) {
            let Some(kind) = view.library.get(file) else {
                continue;
            };
            let seed = match source {
                Source::World(serial) => *serial,
                Source::Glints(id) => *id as u64 | 1 << 40,
                Source::Held(id) => *id as u64 | 1 << 41,
            };
            let mut effect = Effect::new(kind, *position, seed);
            effect.source = sources.get(source).copied();
            effect.magnitude = strengths.get(source).copied().unwrap_or(1.0);
            // Show it as it would be by now.
            let mut behind = age.clamp(0.0, CATCH_UP);
            while behind > 0.0 {
                if closing.is_some_and(|closed| behind <= closed) {
                    effect.close_down();
                }
                effect.update(CATCH_UP_STEP.min(behind), &ground);
                behind -= CATCH_UP_STEP;
            }
            view.running.insert(*source, effect);
        }
        let effect = view.running.get_mut(source).unwrap();
        effect.origin = *position;
        effect.source = sources.get(source).copied();
        if closing.is_some() {
            effect.close_down();
        }
        effect.update(seconds, &ground);
    }
    view.running
        .retain(|_, effect| !(effect.is_closing() && effect.finished()));

    let Ok(camera) = camera.single() else {
        return;
    };
    let mut batches: HashMap<BatchKey, Quads> = HashMap::new();
    let mut shown_models = Vec::new();
    for (source, effect) in &view.running {
        for chain in effect.chains(&ground) {
            add_chain(&chain, camera, &mut batches);
        }
        for draw in effect.draws() {
            if let Look::Mesh {
                name,
                additive,
                slide,
            } = draw.look
            {
                let slid = *slide * world.time as f32;
                shown_models.push(ShownModel {
                    source: *source,
                    id: draw.id,
                    name: name.clone(),
                    position: draw.position,
                    size: draw.size,
                    facing: draw.facing,
                    tint: Tint {
                        alpha: draw.color[3].clamp(0.0, 1.0),
                        additive: *additive,
                        slid: Vec2::new(slid.x.rem_euclid(1.0), slid.y.rem_euclid(1.0)),
                    },
                });
            } else {
                add_quad(&draw, camera, &ground, &mut batches);
            }
        }
    }
    // A physical shield is a solid dome besides the sparks of its effect.
    for (source, (file, position, closing, _)) in &wanted {
        if *file == "SF_PhysicalShieldFX" && closing.is_none() {
            let radius = strengths.get(source).copied().unwrap_or(DOME_RADIUS);
            shown_models.push(ShownModel {
                source: *source,
                id: u64::MAX,
                name: "MSH_S_SOLID_SHIELD".into(),
                position: *position,
                size: radius / DOME_RADIUS,
                facing: None,
                tint: Tint {
                    alpha: 1.0,
                    additive: false,
                    slid: Vec2::ZERO,
                },
            });
        }
    }
    place_models(
        &mut commands,
        view,
        shown_models,
        library.as_deref_mut(),
        &mut ModelAssets {
            meshes: &mut meshes,
            materials: &mut materials,
            images: &mut images,
            inverse_binds: &mut inverse_binds,
        },
        &mut placed,
    );
    // Empty last frame's batches that have nothing this frame.
    for (key, (_, mesh)) in &view.batches {
        if !batches.contains_key(key) {
            let _ = meshes.insert(mesh.id(), Quads::default().mesh());
        }
    }
    for (key, quads) in batches {
        if let Some((_, mesh)) = view.batches.get(&key) {
            let _ = meshes.insert(mesh.id(), quads.mesh());
            continue;
        }
        let material = view
            .materials
            .entry(key.clone())
            .or_insert_with(|| material(&game, &key, &mut images, &mut materials))
            .clone();
        let Some(material) = material else {
            continue;
        };
        let mesh = meshes.add(quads.mesh());
        let entity = commands
            .spawn((
                Mesh3d(mesh.clone()),
                MeshMaterial3d(material),
                Transform::IDENTITY,
                NoFrustumCulling,
                bevy::light::NotShadowCaster,
                LandEntity,
            ))
            .id();
        view.batches.insert(key, (entity, mesh));
    }
}

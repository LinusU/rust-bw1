import bevy_pbr::render::{
    forward_io::{VertexOutput, FragmentOutput},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{apply_pbr_lighting, main_pass_post_lighting_processing},
};

struct SurfaceUniform {
    water: vec4<f32>,
    sun: vec4<f32>,
};

@group(constants::MATERIAL_BIND_GROUP) @binding(100)
var<uniform> surface: SurfaceUniform;

@group(constants::MATERIAL_BIND_GROUP) @binding(101)
var detail_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102)
var detail_sampler: sampler;

// The world units one turn of the detail texture covers, and its middle grey.
const DETAIL_SPAN: f32 = 12.0;
const DETAIL_MIDDLE: f32 = 0.13;

fn hash(point: vec2<f32>) -> f32 {
    let q = fract(vec3(point.xyx) * 0.1031);
    let r = q + dot(q, q.yzx + 33.33);
    return fract((r.x + r.y) * r.z);
}

fn noise(point: vec2<f32>) -> f32 {
    let cell = floor(point);
    let local = fract(point);
    let curve = local * local * (3.0 - 2.0 * local);
    return mix(
        mix(hash(cell), hash(cell + vec2(1.0, 0.0)), curve.x),
        mix(hash(cell + vec2(0.0, 1.0)), hash(cell + vec2(1.0, 1.0)), curve.x),
        curve.y,
    );
}

fn water_color(world: vec3<f32>, to_camera: vec3<f32>) -> vec3<f32> {
    let position = world.xz;
    let seconds = surface.water.x;
    let daylight = surface.water.z;
    let twilight = surface.water.w;

    let warp = noise(position * 0.022 + vec2(seconds * 0.10, -seconds * 0.06));
    let turbulence = noise(position * 0.091 + vec2(-seconds * 0.21, seconds * 0.34));
    let fine = noise(position * 0.23 + vec2(seconds * 0.53, seconds * 0.18)) - 0.5;
    let detail = 1.0 - smoothstep(0.25, 1.0, length(fwidth(position)) * 0.15);
    let swell = sin(dot(position, vec2(0.052, 0.082)) - seconds * 1.55 + warp * 7.0);
    let cross_wave = cos(dot(position, vec2(-0.115, 0.054)) - seconds * 1.27 + turbulence * 4.0);
    let angle = normalize(vec3(
        swell * 0.10 + fine * 0.13 * detail,
        1.0,
        cross_wave * 0.09 + fine * 0.14 * detail,
    ));
    let fresnel = pow(1.0 - clamp(dot(to_camera, angle), 0.0, 1.0), 4.0);
    let water = mix(vec3(0.011, 0.022, 0.037), vec3(0.064, 0.255, 0.31), daylight);
    let sky = mix(vec3(0.022, 0.039, 0.075), vec3(0.2, 0.39, 0.5), daylight)
        + vec3(0.16, 0.055, 0.021) * twilight;
    let highlight = pow(max(dot(reflect(-surface.sun.xyz, angle), to_camera), 0.0), 46.0)
        * max(surface.sun.w, 0.0);
    let variation = 1.0 + (swell * 0.06 + cross_wave * 0.09 + fine * 0.2) * detail;
    // Broad pale and dark patches, drifting slowly.
    let patches = noise(position * 0.014 + vec2(seconds * 0.012, seconds * 0.007))
        + noise(position * 0.047 - vec2(seconds * 0.02, 0.0)) * 0.5;
    return mix(water, sky, fresnel * 0.7) * variation * (0.7 + patches * 0.4)
        + vec3(0.8, 0.77, 0.64) * highlight * 0.42;
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) front: bool) -> FragmentOutput {
    var pbr = pbr_input_from_standard_material(in, front);
    // A model of the land has no sea, and shows its own colours whatever the
    // sun is doing.
    if surface.water.y < 0.0 {
        if pbr.material.base_color.a > 0.5 {
            discard;
        }
        var model: FragmentOutput;
        model.color = main_pass_post_lighting_processing(
            pbr, vec4(pbr.material.base_color.rgb, 1.0));
        return model;
    }
    // Sampled before any branching, and faded out before it would shimmer.
    let detail_uv = in.world_position.xz / DETAIL_SPAN;
    let grain = textureSample(detail_texture, detail_sampler, detail_uv).r;
    let near = 1.0 - smoothstep(0.01, 0.08, length(fwidth(detail_uv)));
    let water_coverage = max(pbr.material.base_color.a, surface.water.y);
    pbr.material.base_color.a = 1.0;
    var color = water_color(in.world_position.xyz, pbr.V);
    if water_coverage < 0.999 {
        let land = apply_pbr_lighting(pbr).rgb * (1.0 + (grain - DETAIL_MIDDLE) * 1.6 * near);
        color = mix(land, color, water_coverage);
    }
    var out: FragmentOutput;
    out.color = main_pass_post_lighting_processing(pbr, vec4(color, 1.0));
    return out;
}

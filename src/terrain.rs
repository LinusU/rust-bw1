use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};

pub const SHORE: f32 = 0.0;
const RADIUS: i32 = 48;
const SIDE: u32 = (RADIUS * 2 + 1) as u32;

fn sample(x: f32, z: f32) -> f32 {
    let plateau = 7.3 - Vec2::new(x / 4.7, z / 4.2).length();
    let ridge = 6.0 * (-((x + 14.0).powi(2) + (z + 11.0).powi(2)) / 105.0).exp();
    let inlet = 4.0 * (-((x - 19.0).powi(2) + (z - 16.0).powi(2)) / 80.0).exp();
    plateau + ridge - inlet + 0.55 * (x * 0.23 + z * 0.19).sin()
}

pub fn height(point: Vec2) -> f32 {
    let corner = point.floor();
    let local = point - corner;
    let a = sample(corner.x, corner.y);
    let b = sample(corner.x + 1.0, corner.y);
    let c = sample(corner.x, corner.y + 1.0);
    if local.x + local.y <= 1.0 {
        a + local.x * (b - a) + local.y * (c - a)
    } else {
        let d = sample(corner.x + 1.0, corner.y + 1.0);
        d + (1.0 - local.x) * (c - d) + (1.0 - local.y) * (b - d)
    }
}

pub fn surface(point: Vec2) -> Vec3 {
    Vec3::new(point.x, height(point), point.y)
}

pub fn mesh() -> Mesh {
    let mut positions = Vec::new();
    let mut colors = Vec::new();
    for z in -RADIUS..=RADIUS {
        for x in -RADIUS..=RADIUS {
            let altitude = sample(x as f32, z as f32);
            positions.push([x as f32, altitude, z as f32]);
            let sand = LinearRgba::new(0.55, 0.37, 0.18, 1.0);
            let grass = LinearRgba::new(0.08, 0.28, 0.16, 1.0);
            let stone = LinearRgba::new(0.29, 0.33, 0.29, 1.0);
            let color = sand
                .mix(&grass, ((altitude - 0.3) / 2.4).clamp(0.0, 1.0))
                .mix(&stone, ((altitude - 7.0) / 4.0).clamp(0.0, 1.0));
            colors.push(color.to_f32_array());
        }
    }

    let mut indices = Vec::new();
    for z in 0..SIDE - 1 {
        for x in 0..SIDE - 1 {
            let a = z * SIDE + x;
            let b = a + 1;
            let c = a + SIDE;
            let d = c + 1;
            indices.extend([a, c, b, b, c, d]);
        }
    }
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
    .with_inserted_indices(Indices::U32(indices));
    mesh.compute_smooth_normals();
    mesh
}

pub fn pick(ray: Ray3d) -> Option<Vec2> {
    let mut previous = 0.0;
    for step in 1..=240 {
        let distance = step as f32 * 0.75;
        let point = ray.get_point(distance);
        let horizontal = point.xz();
        if horizontal.abs().max_element() < RADIUS as f32 && point.y <= height(horizontal) {
            let mut lower = previous;
            let mut upper = distance;
            for _ in 0..8 {
                let midpoint = (lower + upper) * 0.5;
                let point = ray.get_point(midpoint);
                if point.y > height(point.xz()) {
                    lower = midpoint;
                } else {
                    upper = midpoint;
                }
            }
            let hit = ray.get_point(upper).xz();
            return (height(hit) > SHORE).then_some(hit);
        }
        if point.y < SHORE && ray.direction.y <= 0.0 {
            return None;
        }
        previous = distance;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_hits_dry_terrain_and_ignores_water() {
        let direction = Dir3::NEG_Y;
        for point in [Vec2::ZERO, Vec2::new(0.3, 0.8), Vec2::new(-10.2, 5.3)] {
            let ray = Ray3d::new(surface(point) + Vec3::Y * 20.0, direction);
            assert_eq!(pick(ray), Some(point));
        }
        assert_eq!(
            pick(Ray3d::new(Vec3::new(44.0, 40.0, 44.0), direction)),
            None
        );
        let coast = Ray3d::new(Vec3::new(30.0, 20.0, 0.0), direction);
        assert!(height(Vec2::new(30.0, 0.0)) > SHORE);
        assert_eq!(pick(coast), Some(Vec2::new(30.0, 0.0)));
    }
}

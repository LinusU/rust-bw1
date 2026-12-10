use avian3d::collision::collider::{Collider, TrimeshFlags};
use bevy::{mesh::Indices, prelude::*};

#[derive(Default)]
pub(crate) struct TerrainColliderBuilder {
    vertices: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
}

impl TerrainColliderBuilder {
    pub(crate) fn add_block(&mut self, mesh: &Mesh) {
        let positions = mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .and_then(|attribute| attribute.as_float3())
            .expect("terrain block has Float32x3 positions");
        let Some(Indices::U32(indices)) = mesh.indices() else {
            unreachable!("terrain block has 32-bit triangle indices");
        };

        let start = self.vertices.len() as u32;
        self.vertices
            .extend(positions.iter().copied().map(Vec3::from_array));
        let (triangles, remainder) = indices.as_chunks::<3>();
        debug_assert!(remainder.is_empty());
        for triangle in triangles {
            let triangle = triangle.map(|index| start + index);
            debug_assert!({
                let [a, b, c] = triangle.map(|index| self.vertices[index as usize]);
                (b - a).cross(c - a).y > 0.0
            });
            self.triangles.push(triangle);
        }
    }

    pub(crate) fn build(self) -> Option<Collider> {
        // Welded block edges let Avian smooth contact normals across the entire land.
        Collider::try_trimesh_with_config(
            self.vertices,
            self.triangles,
            TrimeshFlags::MERGE_DUPLICATE_VERTICES | TrimeshFlags::FIX_INTERNAL_EDGES,
        )
        .inspect_err(|error| error!("Could not construct terrain collider ({error})"))
        .ok()
    }
}

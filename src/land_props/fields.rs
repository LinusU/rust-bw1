//! Town fields, which start as green shoots and ripen into wheat.
//!
//! The model is the ripe patch. How it looks before then, and how long it
//! takes, are judged by eye from the original, whose fields are still low
//! green rows when a land is new.

use bevy::prelude::*;

/// How tall and what colour new shoots are, beside ripe wheat.
const SHOOT_HEIGHT: f32 = 0.12;
const SHOOT_COLOR: Vec3 = Vec3::new(0.32, 0.5, 0.2);

/// A field, with the materials of its wheat.
#[derive(Component, Clone)]
pub struct Crop(pub(super) Vec<Handle<StandardMaterial>>);

impl Crop {
    /// Shows the field grown from 0, newly sown, to 1, ripe.
    pub fn grow(
        &self,
        ripeness: f32,
        transform: &mut Transform,
        materials: &mut Assets<StandardMaterial>,
    ) {
        let ripeness = ripeness.clamp(0.0, 1.0);
        let height = transform.scale.x * (SHOOT_HEIGHT + (1.0 - SHOOT_HEIGHT) * ripeness);
        if transform.scale.y != height {
            transform.scale.y = height;
        }
        let tint = SHOOT_COLOR.lerp(Vec3::ONE, ripeness);
        let color = Color::srgb(tint.x, tint.y, tint.z);
        for handle in &self.0 {
            if materials.get(handle).is_some_and(|m| m.base_color != color)
                && let Some(mut material) = materials.get_mut(handle)
            {
                material.base_color = color;
            }
        }
    }
}

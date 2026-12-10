//! The original's bitmap fonts, `Data/*Font.fff`, drawn into UI images.
//!
//! A font file holds the room set aside for its glyphs and the height of its
//! lines, then each printable ASCII character's start and width, counting
//! columns across all the glyphs. The glyphs follow one after another, each
//! as its rows of one byte of coverage per texel.

use std::{fs, io, path::Path};

use bevy::{
    asset::RenderAssetUsages,
    image::ImageSampler,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

/// The characters a font holds, from the space.
const GLYPHS: usize = 95;
/// How far the shadow under the letters falls, in texels.
const SHADOW: usize = 1;

struct Font {
    height: usize,
    /// Each glyph's first column and its width.
    glyphs: Vec<(usize, usize)>,
    coverage: Vec<u8>,
}

impl Font {
    fn read(bytes: &[u8]) -> Option<Self> {
        let word = |at: usize| -> Option<usize> {
            Some(u32::from_le_bytes(bytes.get(at * 4..at * 4 + 4)?.try_into().ok()?) as usize)
        };
        let (columns, height) = (word(0)?, word(1)?);
        if !(1..=8192).contains(&columns) || !(1..=256).contains(&height) {
            return None;
        }
        let glyphs = (0..GLYPHS)
            .map(|i| {
                let (x, width) = (word(2 + 2 * i)?, word(3 + 2 * i)?);
                (x + width <= columns).then_some((x, width))
            })
            .collect::<Option<Vec<_>>>()?;
        let start = (2 + 2 * GLYPHS) * 4;
        let coverage = bytes.get(start..start + columns * height)?.to_vec();
        Some(Self {
            height,
            glyphs,
            coverage,
        })
    }

    fn glyph(&self, c: char) -> (usize, usize) {
        let c = match c {
            '\u{2018}' | '\u{2019}' => '\'',
            '\u{201c}' | '\u{201d}' => '"',
            '\u{2013}' | '\u{2014}' => '-',
            c => c,
        };
        (c as usize)
            .checked_sub(' ' as usize)
            .and_then(|i| self.glyphs.get(i))
            .copied()
            .unwrap_or_else(|| self.glyphs['?' as usize - ' ' as usize])
    }

    fn width(&self, text: &str) -> usize {
        text.chars().map(|c| self.glyph(c).1).sum()
    }

    /// Breaks `text` into lines no wider than `limit` texels.
    fn wrap(&self, text: &str, limit: usize) -> Vec<String> {
        let mut lines = Vec::new();
        for paragraph in text.lines() {
            let mut line = String::new();
            for word in paragraph.split_whitespace() {
                let longer = if line.is_empty() {
                    word.to_owned()
                } else {
                    format!("{line} {word}")
                };
                if !line.is_empty() && self.width(&longer) > limit {
                    lines.push(std::mem::replace(&mut line, word.to_owned()));
                } else {
                    line = longer;
                }
            }
            lines.push(line);
        }
        lines
    }

    /// White letters over their shadow, each line centred.
    fn draw(&self, lines: &[String]) -> Image {
        let longest = lines.iter().map(|l| self.width(l)).max().unwrap_or(0);
        let (width, height) = (
            longest.max(1) + SHADOW,
            self.height * lines.len().max(1) + SHADOW,
        );
        let mut letters = vec![0u8; width * height];
        for (row, line) in lines.iter().enumerate() {
            let mut left = (longest - self.width(line)) / 2;
            for c in line.chars() {
                let (x, advance) = self.glyph(c);
                for y in 0..self.height {
                    let from = x * self.height + y * advance;
                    let to = (row * self.height + y) * width + left;
                    letters[to..to + advance].copy_from_slice(&self.coverage[from..from + advance]);
                }
                left += advance;
            }
        }
        let mut pixels = Vec::with_capacity(width * height * 4);
        for y in 0..height {
            for x in 0..width {
                let letter = f32::from(letters[y * width + x]) / 255.0;
                let shadow = if x >= SHADOW && y >= SHADOW {
                    f32::from(letters[(y - SHADOW) * width + x - SHADOW]) / 255.0
                } else {
                    0.0
                };
                let cover = letter + shadow * (1.0 - letter);
                let light = if cover > 0.0 { letter / cover } else { 0.0 };
                let light = (light * 255.0) as u8;
                pixels.extend([light, light, light, (cover * 255.0) as u8]);
            }
        }
        let mut image = Image::new(
            Extent3d {
                width: width as u32,
                height: height as u32,
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            pixels,
            TextureFormat::Rgba8UnormSrgb,
            RenderAssetUsages::default(),
        );
        image.sampler = ImageSampler::linear();
        image
    }
}

/// The original's three sizes of lettering.
#[derive(Resource)]
pub struct GameFonts([Font; 3]);

impl GameFonts {
    pub fn read(install: &Path) -> io::Result<Self> {
        let load = |name: &str| -> io::Result<Font> {
            Font::read(&fs::read(install.join("Data").join(name))?)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid font"))
        };
        Ok(Self([
            load("SmlFont.fff")?,
            load("MedFont.fff")?,
            load("LrgFont.fff")?,
        ]))
    }

    /// The smallest font at least `height` pixels high.
    fn near(&self, height: f32) -> &Font {
        let [small, medium, large] = &self.0;
        [small, medium]
            .into_iter()
            .find(|font| font.height as f32 >= height * 0.9)
            .unwrap_or(large)
    }
}

/// Words on the screen in the original's lettering. The entity's node is
/// sized to fit them.
#[derive(Component, Clone, PartialEq)]
pub struct GameText {
    pub text: String,
    /// The height of a line, in logical pixels.
    pub height: f32,
    /// Where lines break, in logical pixels.
    pub wrap: f32,
    pub colour: Color,
}

pub struct GameTextPlugin;

impl Plugin for GameTextPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(PostUpdate, draw_text.before(bevy::ui::UiSystems::Content));
    }
}

fn draw_text(
    mut commands: Commands,
    fonts: Option<Res<GameFonts>>,
    mut texts: Query<(Entity, &GameText, &mut Node), Changed<GameText>>,
    mut images: ResMut<Assets<Image>>,
) {
    let Some(fonts) = fonts else {
        return;
    };
    for (entity, text, mut node) in &mut texts {
        if text.text.is_empty() {
            node.width = px(0);
            node.height = px(0);
            commands.entity(entity).remove::<ImageNode>();
            continue;
        }
        let font = fonts.near(text.height);
        let scale = text.height / font.height as f32;
        let limit = (text.wrap / scale).max(1.0) as usize;
        let image = font.draw(&font.wrap(&text.text, limit));
        node.width = px(image.width() as f32 * scale);
        node.height = px(image.height() as f32 * scale);
        commands
            .entity(entity)
            .insert(ImageNode::new(images.add(image)).with_color(text.colour));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A font whose every glyph is two texels wide and one high.
    fn font() -> Font {
        Font {
            height: 1,
            glyphs: vec![(0, 2); GLYPHS],
            coverage: vec![255, 0],
        }
    }

    #[test]
    fn wraps_between_words() {
        assert_eq!(font().wrap("ab cd ef", 10), ["ab cd", "ef"]);
        assert_eq!(font().wrap("abcdefgh", 4), ["abcdefgh"]);
    }

    #[test]
    fn reads_the_header_and_glyph_places() {
        let mut bytes = Vec::new();
        for word in [8u32, 2] {
            bytes.extend(word.to_le_bytes());
        }
        for _ in 0..GLYPHS {
            bytes.extend(0u32.to_le_bytes());
            bytes.extend(3u32.to_le_bytes());
        }
        bytes.extend([7; 16]);
        let font = Font::read(&bytes).unwrap();
        assert_eq!((font.width("ab"), font.coverage.len()), (6, 16));
        assert!(Font::read(&bytes[..bytes.len() - 1]).is_none());
    }
}

//! The original's bitmap fonts, `Data/*Font.fff`, drawn into UI images.
//!
//! A font file holds the room set aside for its glyphs and the height of its
//! lines, then each printable ASCII character's start and width, counting
//! columns across all the glyphs. The glyphs follow one after another, each
//! as its rows of one byte of coverage per texel.
//!
//! Speech is lettered in a font for each voice, `Data/j0`, `f1` and `f3`. A
//! `.met` file names each character with its widths and where its picture
//! lies in the `.fnt` file, which holds runs of clear and inked texels in
//! turn, 80 rows to a glyph.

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

/// The rows of a voice font's glyph, and how far they are shrunk on reading.
const VOICE_ROWS: usize = 80;
const VOICE_SHRINK: usize = 2;

#[derive(Clone, Copy, Debug)]
struct Glyph {
    /// Where its picture starts, in rows of the font's height.
    start: usize,
    width: usize,
    /// Where the picture sits against the pen, and how far the pen moves.
    left: isize,
    advance: usize,
}

struct Font {
    height: usize,
    /// The glyphs from the space on.
    glyphs: Vec<Glyph>,
    /// Each glyph's rows, one glyph after another.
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
                (x + width <= columns).then_some(Glyph {
                    start: x,
                    width,
                    left: 0,
                    advance: width,
                })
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

    /// A voice's font from its metrics and pictures.
    fn read_voice(metrics: &[u8], pictures: &[u8]) -> Option<Self> {
        const FIRST: usize = 264;
        const ENTRY: usize = 28;
        let word = |at: usize| -> Option<u32> {
            Some(u32::from_le_bytes(
                metrics.get(at..at + 4)?.try_into().ok()?,
            ))
        };
        let count = word(260)? as usize;
        if word(0)? as usize != VOICE_ROWS || count > 4096 {
            return None;
        }
        let height = VOICE_ROWS / VOICE_SHRINK;
        let mut glyphs = Vec::new();
        let mut coverage = Vec::new();
        for c in ' '..='~' {
            let entry = (0..count)
                .map(|i| FIRST + i * ENTRY)
                .find(|&at| word(at).is_some_and(|w| w & 0xffff == u32::from(c)));
            let Some(at) = entry else {
                glyphs.push(Glyph {
                    start: 0,
                    width: 0,
                    left: 0,
                    advance: height / 4,
                });
                continue;
            };
            let wide = (word(at)? >> 16) as usize;
            // The room before the glyph, its own and the room after it.
            let [before, own, after] = [8, 12, 16].map(|o| word(at + o).map(f32::from_bits));
            let (before, own, after) = (before?, own?, after?);
            let (from, size) = (word(at + 20)? as usize, word(at + 24)? as usize);
            if wide > 512 {
                return None;
            }
            let mut texels = vec![0u8; wide * VOICE_ROWS];
            let mut runs = pictures.get(from..from.checked_add(size)?)?.iter();
            let (mut at, mut inked) = (0, false);
            while let Some(&byte) = runs.next() {
                // 255 stands before a longer run, in two bytes.
                let run = if byte == 255 {
                    usize::from(u16::from_le_bytes([*runs.next()?, *runs.next()?]))
                } else {
                    usize::from(byte)
                };
                if inked {
                    texels.get_mut(at..at + run)?.fill(255);
                }
                at += run;
                inked = !inked;
            }
            let width = wide.div_ceil(VOICE_SHRINK);
            glyphs.push(Glyph {
                start: coverage.len() / height,
                width,
                left: (before / VOICE_SHRINK as f32).round() as isize,
                advance: ((before + own + after) / VOICE_SHRINK as f32)
                    .round()
                    .max(0.0) as usize,
            });
            for y in 0..height {
                for x in 0..width {
                    let mut sum = 0;
                    for dy in 0..VOICE_SHRINK {
                        for dx in 0..VOICE_SHRINK {
                            let (x, y) = (x * VOICE_SHRINK + dx, y * VOICE_SHRINK + dy);
                            if x < wide {
                                sum += usize::from(texels[y * wide + x]);
                            }
                        }
                    }
                    coverage.push((sum / (VOICE_SHRINK * VOICE_SHRINK)) as u8);
                }
            }
        }
        Some(Self {
            height,
            glyphs,
            coverage,
        })
    }

    fn glyph(&self, c: char) -> Glyph {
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
        text.chars().map(|c| self.glyph(c).advance).sum()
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
        // Room for glyphs that reach past their pen positions.
        let margin = self.height / 8;
        let (width, height) = (
            longest.max(1) + SHADOW + 2 * margin,
            self.height * lines.len().max(1) + SHADOW,
        );
        let mut letters = vec![0u8; width * height];
        for (row, line) in lines.iter().enumerate() {
            let mut pen = margin + (longest - self.width(line)) / 2;
            for c in line.chars() {
                let glyph = self.glyph(c);
                for y in 0..self.height {
                    let from = glyph.start * self.height + y * glyph.width;
                    for x in 0..glyph.width {
                        let Some(at) = (pen + x).checked_add_signed(glyph.left) else {
                            continue;
                        };
                        if at < width {
                            let to = &mut letters[(row * self.height + y) * width + at];
                            *to = (*to).max(self.coverage[from + x]);
                        }
                    }
                }
                pen += glyph.advance;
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

/// Whose lettering words are in.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Voice {
    /// The interface's own lettering, not speech.
    #[default]
    Plain,
    GoodSpirit,
    EvilSpirit,
    Other,
}

/// The original's three sizes of lettering, and its three voices.
#[derive(Resource)]
pub struct GameFonts {
    sizes: [Font; 3],
    voices: Option<[Font; 3]>,
}

impl GameFonts {
    pub fn read(install: &Path) -> io::Result<Self> {
        let load = |name: &str| -> io::Result<Font> {
            Font::read(&fs::read(install.join("Data").join(name))?)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid font"))
        };
        let voice = |name: &str| -> Option<Font> {
            let file = |kind| fs::read(install.join(format!("Data/{name}.{kind}"))).ok();
            Font::read_voice(&file("met")?, &file("fnt")?)
        };
        let voices = || Some([voice("f1")?, voice("f3")?, voice("j0")?]);
        Ok(Self {
            sizes: [
                load("SmlFont.fff")?,
                load("MedFont.fff")?,
                load("LrgFont.fff")?,
            ],
            voices: voices(),
        })
    }

    fn of(&self, voice: Voice, height: f32) -> &Font {
        let spoken = match voice {
            Voice::Plain => None,
            Voice::GoodSpirit => Some(0),
            Voice::EvilSpirit => Some(1),
            Voice::Other => Some(2),
        };
        match (&self.voices, spoken) {
            (Some(voices), Some(i)) => &voices[i],
            _ => self.near(height),
        }
    }

    /// The smallest font at least `height` pixels high.
    fn near(&self, height: f32) -> &Font {
        let [small, medium, large] = &self.sizes;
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
    pub voice: Voice,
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
        let font = fonts.of(text.voice, text.height);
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
            glyphs: vec![
                Glyph {
                    start: 0,
                    width: 2,
                    left: 0,
                    advance: 2,
                };
                GLYPHS
            ],
            coverage: vec![255, 0],
        }
    }

    #[test]
    fn wraps_between_words() {
        assert_eq!(font().wrap("ab cd ef", 10), ["ab cd", "ef"]);
        assert_eq!(font().wrap("abcdefgh", 4), ["abcdefgh"]);
    }

    #[test]
    fn reads_a_voice_glyph_from_its_runs() {
        let mut metrics = vec![0u8; 264];
        metrics[0..4].copy_from_slice(&(VOICE_ROWS as u32).to_le_bytes());
        metrics[260..264].copy_from_slice(&1u32.to_le_bytes());
        // An `!`, four texels wide, whose first two rows are inked.
        metrics.extend((u32::from('!') | 4 << 16).to_le_bytes());
        metrics.extend(0u32.to_le_bytes());
        for room in [2.0f32, 4.0, 2.0] {
            metrics.extend(room.to_le_bytes());
        }
        let pictures = [0, 8, 255, 56, 1];
        metrics.extend(0u32.to_le_bytes());
        metrics.extend((pictures.len() as u32).to_le_bytes());
        let font = Font::read_voice(&metrics, &pictures).unwrap();
        let mark = font.glyph('!');
        assert_eq!((mark.width, mark.left, mark.advance), (2, 1, 4));
        assert_eq!(&font.coverage[..4], [255, 255, 0, 0]);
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

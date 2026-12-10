use std::{
    ffi::OsStr,
    fs::{self, File},
    io::{self, Read},
    path::Path,
};

const HEADER_BYTES: usize = 1052;

#[derive(Debug)]
struct LandscapeHeader {
    blocks: u32,
    materials: u32,
    countries: u32,
    preview_textures: u32,
}

impl LandscapeHeader {
    fn read(file: File) -> io::Result<Self> {
        let size = file.metadata()?.len();
        Self::read_from(file, size)
    }

    fn read_from(mut reader: impl Read, size: u64) -> io::Result<Self> {
        let mut header = [0; HEADER_BYTES];
        reader.read_exact(&mut header)?;
        let blocks = word(&header, 0);
        let materials = word(&header, 1028);
        let countries = word(&header, 1032);
        let preview_textures = word(&header, 1048);
        if !(1..=256).contains(&blocks)
            || (
                word(&header, 1036),
                word(&header, 1040),
                word(&header, 1044),
            ) != (
                BLOCK_BYTES as u32,
                MATERIAL_BYTES as u32,
                COUNTRY_BYTES as u32,
            )
            || header[4..1028]
                .iter()
                .any(|&index| u32::from(index) >= blocks)
        {
            return Err(invalid("invalid LND header"));
        }
        let minimum_size = HEADER_BYTES as u64
            + u64::from(blocks - 1) * BLOCK_BYTES as u64
            + u64::from(materials) * MATERIAL_BYTES as u64
            + u64::from(countries) * COUNTRY_BYTES as u64
            + u64::from(preview_textures) * 20
            + 2 * MAP_BYTES as u64;
        if size < minimum_size {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "truncated LND sections",
            ));
        }
        Ok(Self {
            blocks: blocks - 1,
            materials,
            countries,
            preview_textures,
        })
    }
}

const BLOCK_BYTES: usize = 2520;
const COUNTRY_BYTES: usize = 3076;
const MATERIAL_BYTES: usize = 131074;
const TEXTURE_SIDE: usize = 256;
const MAP_BYTES: usize = TEXTURE_SIDE * TEXTURE_SIDE;
pub const CELLS: usize = 16;
pub const CELL_SIDE: f32 = 10.0;

#[derive(Clone, Copy)]
pub struct Cell {
    pub altitude: u8,
    pub light: u8,
    flags: u8,
}

impl Cell {
    pub fn height(self) -> f32 {
        f32::from(self.altitude) * 0.67
    }

    pub fn split(self) -> bool {
        self.flags & 0x80 != 0
    }

    pub fn water(self) -> f32 {
        if self.flags & 0x50 != 0 {
            1.0
        } else if self.flags & 0x20 != 0 {
            0.5
        } else {
            0.0
        }
    }

    pub fn triangle_weights(self, x: f32, z: f32) -> [f32; 4] {
        if self.split() {
            if x + z <= 1.0 {
                [1.0 - x - z, x, z, 0.0]
            } else {
                [0.0, 1.0 - z, 1.0 - x, x + z - 1.0]
            }
        } else if x >= z {
            [1.0 - x, x - z, 0.0, z]
        } else {
            [1.0 - z, 0.0, z - x, x]
        }
    }

    fn country(self) -> usize {
        usize::from(self.flags & 0x0f)
    }
}

pub struct Block {
    pub origin: [f32; 2],
    grid: [usize; 2],
    cells: Vec<Cell>,
}

impl Block {
    fn cell(&self, x: usize, z: usize) -> Cell {
        self.cells[x * (CELLS + 1) + z]
    }
}

#[derive(Clone, Copy)]
pub struct Layers {
    first: usize,
    second: usize,
    blend: f32,
}

impl Layers {
    fn read(entry: &[u8], material_count: u32) -> io::Result<Self> {
        let first = word(entry, 0);
        let second = word(entry, 4);
        let blend = word(entry, 8);
        if first >= material_count || second >= material_count || (first != second && blend > 255) {
            return Err(invalid("invalid LND terrain material reference"));
        }
        // Some retail landscapes leave the coefficient uninitialized when
        // both layers name the same texture.
        Ok(Self {
            first: first as usize,
            second: second as usize,
            blend: if first == second {
                0.0
            } else {
                blend as f32 / 255.0
            },
        })
    }
}

pub struct Landscape {
    pub blocks: Vec<Block>,
    block_indices: [[Option<usize>; 32]; 32],
    countries: Vec<Vec<Layers>>,
    materials: Vec<Vec<[f32; 3]>>,
    noise: Vec<u8>,
    /// The relief that grains the ground, around a middle grey.
    bump: Vec<u8>,
    bump_mean: f32,
    /// The grain of ground seen close up, if the installation has it.
    pub detail: Option<Vec<u8>>,
}

impl Landscape {
    pub fn read(path: &Path) -> io::Result<Self> {
        let file = File::open(path)?;
        let length = file.metadata()?.len();
        let mut landscape = Self::read_from(io::BufReader::new(file), length)?;
        // Lands sit in `Data/Landscape`, beside the textures they share.
        landscape.detail = path
            .parent()
            .and_then(Path::parent)
            .and_then(|data| std::fs::read(data.join("Textures/smallbumpa.raw")).ok())
            .filter(|bytes| bytes.len() == MAP_BYTES);
        Ok(landscape)
    }

    pub(crate) fn read_from(mut reader: impl Read + io::Seek, length: u64) -> io::Result<Self> {
        let header = LandscapeHeader::read_from(&mut reader, length)?;
        Self::read_sections(reader, header, length - HEADER_BYTES as u64)
    }

    fn read_sections(
        mut reader: impl Read + io::Seek,
        header: LandscapeHeader,
        remaining: u64,
    ) -> io::Result<Self> {
        let section_bytes = u64::from(header.blocks) * BLOCK_BYTES as u64
            + u64::from(header.countries) * COUNTRY_BYTES as u64
            + u64::from(header.materials) * MATERIAL_BYTES as u64
            + 2 * MAP_BYTES as u64;
        let mut preview_bytes = remaining - section_bytes;
        for _ in 0..header.preview_textures {
            let mut prefix = [0; 20];
            reader.read_exact(&mut prefix)?;
            // The length includes its own four bytes, after the 16-byte prefix.
            let record = 16 + u64::from(word(&prefix, 16));
            if record < 20 || record > preview_bytes {
                return Err(invalid("invalid LND preview texture length"));
            }
            preview_bytes -= record;
            reader.seek_relative((record - 20) as i64)?;
        }

        let mut blocks = Vec::new();
        let mut block_indices = [[None; 32]; 32];
        for _ in 0..header.blocks {
            let mut bytes = [0; BLOCK_BYTES];
            reader.read_exact(&mut bytes)?;
            let grid = [word(&bytes, 2324) as usize, word(&bytes, 2328) as usize];
            let origin = [
                f32::from_bits(word(&bytes, 2316)),
                f32::from_bits(word(&bytes, 2320)),
            ];
            if grid.iter().any(|&axis| axis >= 32)
                || origin.iter().any(|axis| !axis.is_finite())
                || block_indices[grid[0]][grid[1]].is_some()
            {
                return Err(invalid("invalid or duplicate LND block coordinates"));
            }
            block_indices[grid[0]][grid[1]] = Some(blocks.len());
            let cells = bytes[..2312]
                .chunks_exact(8)
                .map(|cell| Cell {
                    light: cell[3],
                    altitude: cell[4],
                    flags: cell[6],
                })
                .collect();
            blocks.push(Block {
                origin,
                grid,
                cells,
            });
        }

        let mut countries = Vec::new();
        for _ in 0..header.countries {
            let mut bytes = [0; COUNTRY_BYTES];
            reader.read_exact(&mut bytes)?;
            let layers = bytes[4..]
                .chunks_exact(12)
                .map(|entry| Layers::read(entry, header.materials))
                .collect::<io::Result<Vec<_>>>()?;
            countries.push(layers);
        }
        if blocks.is_empty()
            || blocks
                .iter()
                .flat_map(|block| &block.cells)
                .any(|cell| cell.country() >= countries.len())
        {
            return Err(invalid("empty LND terrain or invalid country reference"));
        }

        let mut materials = Vec::new();
        let mut bytes = vec![0; MATERIAL_BYTES];
        for _ in 0..header.materials {
            reader.read_exact(&mut bytes)?;
            materials.push(
                bytes[2..]
                    .chunks_exact(2)
                    .map(|pixel| {
                        let value = u16::from_le_bytes([pixel[0], pixel[1]]);
                        [10, 5, 0].map(|shift| f32::from((value >> shift) & 31) / 31.0)
                    })
                    .collect(),
            );
        }
        let mut noise = vec![0; MAP_BYTES];
        reader.read_exact(&mut noise)?;
        let mut bump = vec![0; MAP_BYTES];
        reader.read_exact(&mut bump)?;
        Ok(Self {
            blocks,
            block_indices,
            countries,
            materials,
            noise,
            bump_mean: (bump.iter().map(|&b| f32::from(b)).sum::<f32>() / MAP_BYTES as f32)
                .max(1.0),
            bump,
            detail: None,
        })
    }

    pub fn cell(&self, block: &Block, x: usize, z: usize) -> Cell {
        // Adjacent blocks duplicate boundary samples, but can disagree on water flags.
        // Prefer the block that owns the sample in the global grid.
        let owner_x = block.grid[0] + x / CELLS;
        let owner_z = block.grid[1] + z / CELLS;
        let owner = self
            .block_indices
            .get(owner_x)
            .and_then(|row| row.get(owner_z));
        if let Some(Some(index)) = owner {
            self.blocks[*index].cell(x % CELLS, z % CELLS)
        } else {
            block.cell(x, z)
        }
    }

    pub fn water_at(&self, block: &Block, x: usize, z: usize) -> f32 {
        let cell = self.cell(block, x, z);
        let gx = block.grid[0] * CELLS + x;
        let gz = block.grid[1] * CELLS + z;
        let (ix, iz) = (gx / CELLS, gz / CELLS);
        let (left, top) = (gx.saturating_sub(1) / CELLS, gz.saturating_sub(1) / CELLS);
        let touches_ocean = [(ix, iz), (left, iz), (ix, top), (left, top)]
            .iter()
            .any(|&(x, z)| {
                self.block_indices
                    .get(x)
                    .and_then(|row| row.get(z))
                    .is_none_or(Option::is_none)
            });
        if cell.altitude == 0 || touches_ocean {
            1.0
        } else {
            cell.water()
        }
    }

    pub fn height_at(&self, x: f32, z: f32) -> Option<f32> {
        let span = CELL_SIDE * CELLS as f32;
        let grid_x = (x / span).floor() as usize;
        let grid_z = (z / span).floor() as usize;
        let index = self.block_indices.get(grid_x)?.get(grid_z)?.as_ref()?;
        let block = &self.blocks[*index];
        let tx = (x - block.origin[0]) / CELL_SIDE;
        let tz = (z - block.origin[1]) / CELL_SIDE;
        if !(0.0..CELLS as f32).contains(&tx) || !(0.0..CELLS as f32).contains(&tz) {
            return None;
        }
        let x = tx as usize;
        let z = tz as usize;
        let a = self.cell(block, x, z);
        let weights = a.triangle_weights(tx.fract(), tz.fract());
        Some(
            [
                a,
                self.cell(block, x + 1, z),
                self.cell(block, x, z + 1),
                self.cell(block, x + 1, z + 1),
            ]
            .into_iter()
            .zip(weights)
            .map(|(cell, weight)| cell.height() * weight)
            .sum(),
        )
    }

    pub fn layers(&self, block: &Block, x: usize, z: usize) -> Layers {
        let cell = self.cell(block, x, z);
        let ix = (block.grid[0] * CELLS + x) % TEXTURE_SIDE;
        let iz = (block.grid[1] * CELLS + z) % TEXTURE_SIDE;
        let altitude = cell
            .altitude
            .wrapping_add(self.noise[iz * TEXTURE_SIDE + ix]);
        self.countries[cell.country()][usize::from(altitude)]
    }

    pub fn sample(&self, layers: Layers, x: usize, z: usize) -> [f32; 3] {
        let i = (z % TEXTURE_SIDE) * TEXTURE_SIDE + x % TEXTURE_SIDE;
        let first = self.materials[layers.first][i];
        let second = self.materials[layers.second][i];
        // The map's own middle leaves the land as bright as it was.
        let grain = f32::from(self.bump[i]) / self.bump_mean;
        std::array::from_fn(|channel| {
            let color = first[channel] + (second[channel] - first[channel]) * layers.blend;
            (color * grain).min(1.0)
        })
    }
}

fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..][..4].try_into().unwrap())
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

pub fn inspect(installation: &Path) -> io::Result<()> {
    let landscape = installation.join("Data").join("Landscape");
    let mut files = Vec::new();
    discover(&landscape, &mut files)?;
    files.sort();
    if files.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no .lnd files under Data/Landscape",
        ));
    }
    println!(
        "{:<28} {:>8} {:>10} {:>10} {:>10}",
        "File", "Blocks", "Materials", "Countries", "Previews"
    );
    let mut invalid = 0;
    for path in files {
        let name = path.strip_prefix(&landscape).unwrap_or(&path).display();
        match File::open(&path).and_then(LandscapeHeader::read) {
            Ok(header) => println!(
                "{name:<28} {:>8} {:>10} {:>10} {:>10}",
                header.blocks, header.materials, header.countries, header.preview_textures,
            ),
            Err(error) => {
                invalid += 1;
                eprintln!("{name}: {error}");
            }
        }
    }
    if invalid > 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{invalid} unreadable landscape files"),
        ));
    }
    Ok(())
}

fn discover(directory: &Path, files: &mut Vec<std::path::PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        if kind.is_dir() {
            discover(&path, files)?;
        } else if kind.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case(OsStr::new("lnd")))
        {
            files.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn ignores_unused_blend_coefficients_between_identical_textures() {
        let mut entry = [0; 12];
        entry[8..].copy_from_slice(&0xcdcd_cdcd_u32.to_le_bytes());
        let layers = Layers::read(&entry, 2).unwrap();
        assert_eq!(layers.blend, 0.0);

        entry[4..8].copy_from_slice(&1_u32.to_le_bytes());
        assert!(Layers::read(&entry, 2).is_err());
    }

    #[test]
    fn rejects_preview_records_that_overlap_the_terrain_section() {
        let header = LandscapeHeader {
            blocks: 1,
            materials: 1,
            countries: 1,
            preview_textures: 1,
        };
        let mut preview = [0; 20];
        preview[16..].copy_from_slice(&5_u32.to_le_bytes());
        let length = (20 + BLOCK_BYTES + COUNTRY_BYTES + MATERIAL_BYTES + 2 * MAP_BYTES) as u64;
        let result = Landscape::read_sections(Cursor::new(preview), header, length);
        assert!(matches!(result, Err(error) if error.kind() == io::ErrorKind::InvalidData));
    }

    #[test]
    fn adjacent_blocks_use_the_same_boundary_water_flag() {
        let dry = Cell {
            altitude: 0,
            light: 255,
            flags: 0,
        };
        let wet = Cell { flags: 0x10, ..dry };
        let mut block_indices = [[None; 32]; 32];
        block_indices[0][0] = Some(0);
        block_indices[1][0] = Some(1);
        let landscape = Landscape {
            blocks: vec![
                Block {
                    origin: [0.0, 0.0],
                    grid: [0, 0],
                    cells: vec![dry; 289],
                },
                Block {
                    origin: [160.0, 0.0],
                    grid: [1, 0],
                    cells: vec![wet; 289],
                },
            ],
            block_indices,
            countries: vec![],
            materials: vec![],
            noise: vec![],
            bump: vec![128; MAP_BYTES],
            bump_mean: 128.0,
            detail: None,
        };
        assert_eq!(landscape.cell(&landscape.blocks[0], 15, 8).water(), 0.0);
        assert_eq!(landscape.cell(&landscape.blocks[0], 16, 8).water(), 1.0);
        assert_eq!(landscape.cell(&landscape.blocks[1], 0, 8).water(), 1.0);
    }
}

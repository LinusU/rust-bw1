use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
};

use serde::Serialize;

const DATA_DIRECTORIES: [&str; 4] = ["Data", "Scripts", "Audio", "Online Maps"];
const BW1_QUEST_VERSION: u32 = 7;

#[derive(Serialize)]
pub struct Inventory {
    pub total_files: usize,
    directories: BTreeMap<String, DirectoryInventory>,
    compiled_quests: Vec<CompiledQuest>,
}

#[derive(Default, Serialize)]
struct DirectoryInventory {
    file_count: usize,
    by_extension: BTreeMap<String, usize>,
}

#[derive(Serialize)]
struct CompiledQuest {
    path: String,
    size_bytes: u64,
    header: QuestHeader,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum QuestHeader {
    Recognized { version: u32 },
    OtherVersion { version: u32 },
    InvalidMagic,
    Truncated,
}

pub fn inventory(install: &Path) -> io::Result<Inventory> {
    let mut directories = BTreeMap::new();
    let mut compiled_quests = Vec::new();
    for entry in fs::read_dir(install)? {
        let entry = entry?;
        let name = entry.file_name();
        if !DATA_DIRECTORIES
            .iter()
            .any(|directory| name.eq_ignore_ascii_case(directory))
            || !entry.file_type()?.is_dir()
        {
            continue;
        }

        let directory = scan_directory(&entry.path(), install, &mut compiled_quests)?;
        directories.insert(name.to_string_lossy().into_owned(), directory);
    }

    compiled_quests.sort_by(|first, second| first.path.cmp(&second.path));
    Ok(Inventory {
        total_files: directories
            .values()
            .map(|directory| directory.file_count)
            .sum(),
        directories,
        compiled_quests,
    })
}

fn scan_directory(
    directory: &Path,
    install: &Path,
    compiled_quests: &mut Vec<CompiledQuest>,
) -> io::Result<DirectoryInventory> {
    let mut pending = vec![directory.to_path_buf()];
    let mut inventory = DirectoryInventory::default();
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = entry.path();
            if kind.is_dir() {
                pending.push(path);
            } else if kind.is_file() {
                let extension = path
                    .extension()
                    .filter(|extension| !extension.is_empty())
                    .map(|extension| extension.to_string_lossy().to_ascii_lowercase())
                    .unwrap_or_else(|| "(no extension)".into());
                if extension == "chl" {
                    compiled_quests.push(read_quest(path, install)?);
                }
                inventory.file_count += 1;
                *inventory.by_extension.entry(extension).or_default() += 1;
            }
        }
    }
    Ok(inventory)
}

fn read_quest(path: PathBuf, install: &Path) -> io::Result<CompiledQuest> {
    let file = File::open(&path)?;
    let size_bytes = file.metadata()?.len();
    let header = read_quest_header(file)?;
    Ok(CompiledQuest {
        path: path
            .strip_prefix(install)
            .unwrap_or(&path)
            .to_string_lossy()
            .into_owned(),
        size_bytes,
        header,
    })
}

fn read_quest_header(mut reader: impl Read) -> io::Result<QuestHeader> {
    // See the header section of openblack's Challenge File format documentation.
    let mut header = [0; 8];
    if let Err(error) = reader.read_exact(&mut header) {
        return match error.kind() {
            io::ErrorKind::UnexpectedEof => Ok(QuestHeader::Truncated),
            _ => Err(error),
        };
    }
    if &header[..4] != b"LHVM" {
        return Ok(QuestHeader::InvalidMagic);
    }
    let version = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
    if version == BW1_QUEST_VERSION {
        Ok(QuestHeader::Recognized { version })
    } else {
        Ok(QuestHeader::OtherVersion { version })
    }
}

pub fn print(inventory: &Inventory) {
    println!(
        "Installed files by extension ({} total)",
        inventory.total_files
    );
    for (name, directory) in &inventory.directories {
        println!("  {name} ({} files)", directory.file_count);
        let entries: Vec<_> = directory
            .by_extension
            .iter()
            .map(|(extension, count)| format!("{extension}={count}"))
            .collect();
        for line in entries.chunks(8) {
            println!("    {}", line.join("  "));
        }
    }

    println!("\nCompiled quest headers");
    if inventory.compiled_quests.is_empty() {
        println!("  No .chl files found");
    }
    for quest in &inventory.compiled_quests {
        let status = match quest.header {
            QuestHeader::Recognized { version } => format!("LHVM v{version} header"),
            QuestHeader::OtherVersion { version } => {
                format!("LHVM v{version}, different game version")
            }
            QuestHeader::InvalidMagic => "invalid magic".into(),
            QuestHeader::Truncated => "truncated header".into(),
        };
        println!("  {}  {} bytes  {status}", quest.path, quest.size_bytes);
    }
}

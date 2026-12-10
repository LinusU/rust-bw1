use std::{
    collections::BTreeMap,
    fs,
    io::{self, Cursor},
    path::{Path, PathBuf},
};

use serde::Serialize;

use crate::{
    land_props::{PlacementAudit, placement_arity},
    legacy::Landscape,
    legacy_inventory::{self, Inventory},
};

#[derive(Default, Serialize)]
struct Counts {
    calls: usize,
    resolved: usize,
    filtered: usize,
    rejected: usize,
    unverified: usize,
    inventory_only: usize,
}

impl Counts {
    fn add(&mut self, other: &Self) {
        self.calls += other.calls;
        self.resolved += other.resolved;
        self.filtered += other.filtered;
        self.rejected += other.rejected;
        self.unverified += other.unverified;
        self.inventory_only += other.inventory_only;
    }
}

#[derive(Serialize)]
struct MapReport {
    path: PathBuf,
    landscape_reference: Option<String>,
    blocks: Option<usize>,
    terrain_issue: Option<String>,
    commands: BTreeMap<String, Counts>,
    placement_issues: BTreeMap<String, String>,
}

#[derive(Serialize)]
struct Report {
    inventory: Inventory,
    maps: Vec<MapReport>,
    commands: BTreeMap<String, Counts>,
    placement_probe_issue: Option<String>,
}

pub fn run(install: &Path, json: bool) -> io::Result<()> {
    let install = install.canonicalize()?;
    let inventory = legacy_inventory::inventory(&install)?;
    if inventory.total_files == 0 {
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no game data directories found",
        ));
    }
    let info = read_inside(&install, "Scripts/info.dat");
    let meshes = read_inside(&install, "Data/AllMeshes.g3d");
    let probe = match (&info, &meshes) {
        (Ok(info), Ok(meshes)) => PlacementAudit::new(&install, info, meshes),
        (Err(error), _) | (_, Err(error)) => Err(io::Error::other(error.to_string())),
    };
    let placement_probe_issue = probe.as_ref().err().map(ToString::to_string);
    let probe = probe.as_ref().ok();

    let mut maps = Vec::new();
    let mut files = Vec::new();
    collect(&install.join("Scripts"), "txt", &mut files)?;
    collect(&install.join("Online Maps"), "map", &mut files)?;
    files.sort();
    for path in files {
        let relative = path.strip_prefix(&install).unwrap_or(&path).to_path_buf();
        let data = fs::read(&path)?;
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("map"))
        {
            match online_sections(&data) {
                Ok((script, terrain)) => {
                    let script = String::from_utf8_lossy(script);
                    let terrain = Landscape::read_from(Cursor::new(terrain), terrain.len() as u64);
                    maps.push(audit_map(relative, &script, terrain, probe));
                }
                Err(error) => maps.push(audit_map(relative, "", Err(error), probe)),
            }
        } else {
            let script = String::from_utf8_lossy(&data);
            if let Some(reference) = landscape_reference(&script) {
                let terrain =
                    resolve_inside(&install, reference).and_then(|path| Landscape::read(&path));
                maps.push(audit_map(relative, &script, terrain, probe));
            }
        }
    }

    let mut total = BTreeMap::<String, Counts>::new();
    for map in &maps {
        for (command, counts) in &map.commands {
            total.entry(command.clone()).or_default().add(counts);
        }
    }
    let report = Report {
        inventory,
        maps,
        commands: total,
        placement_probe_issue,
    };
    if json {
        serde_json::to_writer_pretty(io::stdout().lock(), &report).map_err(io::Error::other)?;
        println!();
    } else {
        print(&report);
    }
    Ok(())
}

fn read_inside(root: &Path, reference: &str) -> io::Result<Vec<u8>> {
    resolve_inside(root, reference).and_then(fs::read)
}

fn resolve_inside(root: &Path, reference: &str) -> io::Result<PathBuf> {
    if reference.is_empty() || reference.starts_with(['/', '\\']) || reference.contains(':') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected an installation-relative data path",
        ));
    }
    let mut path = root.to_path_buf();
    for component in reference.split(['/', '\\']) {
        match component {
            "" | "." => continue,
            ".." => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "parent directory is outside the data path",
                ));
            }
            _ => {}
        }
        let exact = path.join(component);
        if exact.exists() {
            path = exact;
        } else {
            let mut matching = None;
            for entry in fs::read_dir(&path)? {
                let entry = entry?;
                if entry.file_name().eq_ignore_ascii_case(component) {
                    if matching.replace(entry.path()).is_some() {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("ambiguous data path {reference}"),
                        ));
                    }
                }
            }
            path = matching.ok_or_else(|| {
                io::Error::new(io::ErrorKind::NotFound, format!("{reference} is absent"))
            })?;
        }
        path = path.canonicalize()?;
        if !path.starts_with(root) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "data path escapes the installation",
            ));
        }
    }
    Ok(path)
}

fn collect(dir: &Path, extension: &str, files: &mut Vec<PathBuf>) -> io::Result<()> {
    if !dir.is_dir() || fs::symlink_metadata(dir)?.is_symlink() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let path = entry.path();
        if kind.is_dir() {
            collect(&path, extension, files)?;
        } else if kind.is_file()
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
        {
            files.push(path);
        }
    }
    Ok(())
}

fn command(line: &str) -> Option<(&str, &str)> {
    let (name, args) = line.trim().split_once('(')?;
    if name.is_empty()
        || !name.as_bytes()[0].is_ascii_uppercase()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
    {
        return None;
    }
    Some((name, args))
}

fn landscape_reference(script: &str) -> Option<&str> {
    script.lines().find_map(|line| match command(line) {
        Some(("LOAD_LANDSCAPE", body)) => {
            let (path, _) = body.trim().strip_prefix('"')?.split_once('"')?;
            Some(path)
        }
        _ => None,
    })
}

fn online_sections(data: &[u8]) -> io::Result<(&[u8], &[u8])> {
    let invalid = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid online map section lengths",
        )
    };
    let header = data.get(..8).ok_or_else(invalid)?;
    let script = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
    let terrain = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
    let script_end = 8_usize.checked_add(script).ok_or_else(invalid)?;
    if script == 0 || terrain == 0 || script_end.checked_add(terrain) != Some(data.len()) {
        return Err(invalid());
    }
    Ok((&data[8..script_end], &data[script_end..]))
}

fn audit_map(
    path: PathBuf,
    script: &str,
    terrain: io::Result<Landscape>,
    probe: Option<&PlacementAudit<'_>>,
) -> MapReport {
    let mut commands = BTreeMap::<String, Counts>::new();
    let mut placement_issues = BTreeMap::new();
    for (line_number, line) in script.lines().enumerate() {
        let Some((name, _)) = command(line) else {
            continue;
        };
        let counts = commands.entry(name.to_owned()).or_default();
        counts.calls += 1;
        if placement_arity(name).is_none() {
            counts.inventory_only += 1;
            continue;
        }
        let (Ok(land), Some(probe)) = (&terrain, probe) else {
            counts.unverified += 1;
            continue;
        };
        match probe.resolves(line, land) {
            Ok(true) => counts.resolved += 1,
            Ok(false) => counts.filtered += 1,
            Err(error) => {
                counts.rejected += 1;
                placement_issues
                    .entry(name.to_owned())
                    .or_insert_with(|| format!("line {}: {error}", line_number + 1));
            }
        }
    }
    MapReport {
        path,
        landscape_reference: landscape_reference(script).map(str::to_owned),
        blocks: terrain.as_ref().ok().map(|land| land.blocks.len()),
        terrain_issue: terrain.err().map(|error| error.to_string()),
        commands,
        placement_issues,
    }
}

fn totals<'a>(counts: impl IntoIterator<Item = &'a Counts>) -> Counts {
    let mut total = Counts::default();
    for counts in counts {
        total.add(counts);
    }
    total
}

fn print(report: &Report) {
    legacy_inventory::print(&report.inventory);
    println!("\nMap data and placement coverage");
    if let Some(error) = &report.placement_probe_issue {
        println!("Placement checks unavailable ({error})");
    }
    for map in &report.maps {
        let total = totals(map.commands.values());
        if let Some(blocks) = map.blocks {
            println!(
                "{}  |  {blocks} blocks  |  {} placements resolved  |  {} calls",
                map.path.display(),
                total.resolved,
                total.calls,
            );
        } else {
            println!(
                "{}  |  {}  |  {} calls",
                map.path.display(),
                map.terrain_issue
                    .as_deref()
                    .unwrap_or("terrain unavailable"),
                total.calls,
            );
        }
    }
    let total = totals(report.commands.values());
    println!(
        "\n{} map sources, {} calls, {} distinct command names",
        report.maps.len(),
        total.calls,
        report.commands.len(),
    );
    println!(
        "{:<28} {:>7} {:>9} {:>9} {:>9} {:>10} {:>10}",
        "Command", "Calls", "Resolved", "Filtered", "Rejected", "Unverified", "Inventory"
    );
    for (command, counts) in &report.commands {
        println!(
            "{command:<28} {:>7} {:>9} {:>9} {:>9} {:>10} {:>10}",
            counts.calls,
            counts.resolved,
            counts.filtered,
            counts.rejected,
            counts.unverified,
            counts.inventory_only,
        );
    }
    println!(
        "\nResolved counts check the placement decoder and L3D header. Inventory counts are calls without a viewer placement decoder."
    );
    println!("Use --json for per-map counts, terrain errors, and placement diagnostics.");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn online_map_uses_only_the_declared_script_span() {
        let script = b"LOAD_LANDSCAPE(\".\\Online Maps\\example.lnd\")\n";
        let terrain = b"CREATE_ABODE(garbage)";
        let mut container = (script.len() as u32).to_le_bytes().to_vec();
        container.extend((terrain.len() as u32).to_le_bytes());
        container.extend(script);
        container.extend(terrain);

        assert_eq!(
            online_sections(&container).unwrap(),
            (script.as_slice(), terrain.as_slice())
        );
        assert!(online_sections(&container[..container.len() - 1]).is_err());
    }

    #[test]
    fn extracts_a_landscape_reference_without_reading_comments_as_commands() {
        let script = "rem LOAD_LANDSCAPE(\"ignored\")\r\n**** Player[0] ****\r\nLOAD_LANDSCAPE(\".\\Data\\Landscape\\Land1.lnd\")\r\n";
        assert_eq!(
            landscape_reference(script),
            Some(".\\Data\\Landscape\\Land1.lnd")
        );
        assert!(command("**** Player[0] ****").is_none());
    }
}

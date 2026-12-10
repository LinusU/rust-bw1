# rust-bw1

## Play the original campaign

The engine runs the original campaign's compiled scripts
(`Scripts/challenge.chl`) on its own script VM. It reads the lands, dialogue
and models from a retail 1.42 installation, which it opens read-only. Nothing
from the installation is copied into this repository.

```sh
cargo run --locked --release -- --play-campaign /path/to/black-and-white-142
```

Add a land number from 1 to 5 to start on a later land. The story moves on
to the next land on its own when a land's scripts finish.

| Input | Action |
| --- | --- |
| W, A, S, D | Pan the camera |
| Q, E or right drag | Rotate |
| R, F | Tilt |
| Mouse wheel | Zoom |
| Click | Pick up, drop, activate a scroll, tap a miracle, or press a button |
| Click the creature, then drag | Stroke it; X slaps it |
| Double-click | Send the camera there, or tie the leash to what was clicked |
| Shift+click | Look at something without picking it up |
| T | Throw what the hand holds at the land under the cursor |
| L | Put the leash on the creature or let it go |
| Space | Skip to the next line of dialogue |
| P | Pause |
| F1 | Show the controls, the land and its challenges |
| Cmd+S (Ctrl+S) | Save the game |
| Cmd+O (Ctrl+O) | Load the last save |

### Save and load

Cmd+S saves the game, and Cmd+O goes back to the last save (Ctrl on Linux
and Windows). The save goes to `~/Library/Application Support/rust-bw1/quicksave.sav`
on macOS, `%APPDATA%\rust-bw1` on Windows and `~/.local/share/rust-bw1`
elsewhere. To start the window from a save, use:

```sh
cargo run --locked --release -- --load-campaign /path/to/black-and-white-142 [save]
```

Without a path it loads the quick save. A save stores only what play
changed and reads the scripts and lands again from the installation, so it
needs the same 1.42 installation it was made with.

The campaign's movies are Bink video, which the window plays through
[ffmpeg](https://ffmpeg.org) if it is installed; Esc skips one. Without
ffmpeg the screen stays black for a moment instead.

To cast a one-shot miracle, tap it to ready it in the hand, then click where
it should land. A food miracle fills the village store it lands on.

In a fight, click the opponent to strike, click your creature to block, and
click the ground to dodge.

The creature does not model the original's learning mind. It walks, carries,
eats, fights and pulls things up when the scripts or the player tell it to.

### Play it without a window

A stand-in player can play the campaign without a window. It reads what the
scripts wait for and does it: it follows lessons, answers questions, carries
objects, leads the creature and fights.

```sh
cargo run --locked --release -- --campaign-headless /path/to/black-and-white-142 7500 1
```

The arguments are the game seconds to play and the land to start on. The
run prints the dialogue and the story's progress. From Land 1, the stand-in
player reaches the end of the campaign after about 6900 game seconds, which
takes under half a minute in a release build. Set `CAMPAIGN_TRACE=1`
to also print what the scripts wait for. `--capture-campaign` plays the
same way, then saves a picture of the land it reached:

```sh
cargo run --locked --release -- --capture-campaign /path/to/black-and-white-142 400 land.png 2
```

## Campaign land viewer

Select `Land1`, `Land2`, `Land3`, `Land4`, `Land5`, or the tutorial `LandT`.
The viewer opens the corresponding `.lnd` and placement `.txt` directly
from a retail installation.

```sh
cargo run --locked -- --view-land /path/to/black-and-white-142 Land2
```

`--view-land1` remains available as a shortcut for Land 1.

Hold the right mouse button to look around. Use W, A, S, and D to fly, Q and E
to descend and ascend, and Shift to move faster. Press 1, 2, 3, or 4 to jump
to dawn, noon, dusk, or midnight. Space pauses or resumes the day cycle
while the water continues to move.

To throw a rock, descend with Q and aim the centre reticle with the right
mouse button. Hold the left mouse button to charge, then release to throw.
A quick click is a short throw. The charge meter shows the current power.
Avian uses the terrain's render triangles for collisions and a convex hull
of the original limestone rock mesh. Hard hits uproot individual trees.
Reopen the land to reset the scene.

Aim the centre reticle at the ground to cast a spell. The spell panel shows
when each spell is ready.

| Key | Spell | Effect |
| --- | --- | --- |
| F | Fireball | Launch a fireball that bursts and topples nearby trees on impact. |
| G | Gale | Send a gust across the target area to topple trees and shove loose rocks. |
| H | Rain | Douse fires, restore and grow living trees, and sprout up to three saplings on dry ground near mature trees. |
| J | Starfall | Drop a tumbling boulder that sends a shockwave through the impact area. |
| K | Protective Shell | Raise an amber sphere for 15 seconds. Rocks and Starfall boulders rebound. Fireball and Lightning pass through. |
| L | Spell Ward | Raise a violet sphere for 15 seconds. It absorbs Fireball and Lightning while rocks pass through. |
| T | Lightning | Send a branching bolt from the camera toward the tree or building under the reticle. The strike damages the target and can set wood alight. |

Fire continues to damage trees and selected timber buildings after a strike.
Trees can topple and buildings can collapse. Rain extinguishes nearby fires.

The viewer loads the original terrain materials, trees, forests, rocks,
fences, monuments, homes, and town centres. The placement decoder resolves
the retail `Scripts/info.dat` tables and loads models and textures from
`Data/AllMeshes.g3d`. It also loads lanterns, bonfires, authored loose
objects, gates, cave props, worship altars and their enclosures, crop patches, and spell
dispensers. Gates and cave props use their bind pose. Citadels use the
completed neutral exterior at its middle growth stage and its texture from
`Data/Citadel/OutsideMeshes`.
Placement transforms come from the map records. The viewer uses the
retail 1.20/1.42 info table layout and was tested on 1.42.

Villagers start at their scripted positions and use the original models and
animation clips. Adults fish from shore, harvest fields, collect wood, and
tend sheep. They carry supplies back to their town. When stocks are good,
villagers idle or stroll near home. Nearby adults interrupt work to rush to
a burning building and throw water on it. Press V to toggle the walk preview.

Sheep graze near their original flocks. Wolves roam near their authored woods,
and birds circle above the landscape. The viewer loads these animals from
the installed mesh and animation archives. Fixed Drydock comparisons use
the scripted starting positions and the selected villager pose.

The water shader animates waves across the ocean and the original terrain's
coastline mask. The day cycle controls the sun, shadows, ambient light, and
sky and water colors. Fish farms and empty pots have no visible placement in
the initial scene, and planned buildings await construction. The viewer's
village work loop uses the map's authored fields, fish farms, and storage
pits. The viewer displays the crop patch mesh at each
field. The original applies terrain furrows and varies crop visibility
with age. The Drydock checkpoint can also include additional worship sites
placed by the original simulation.

[Terrain format](https://github.com/openblack/openblack/wiki/Land-Island-%28.lnd%29)
· [Mesh archive format](https://github.com/openblack/openblack/wiki/Mesh-Pack-%28.G3D%29)
· [L3D mesh format](https://github.com/openblack/openblack/wiki/Mesh-File-%28.L3D%29)
· [Citadel model and texture selection](https://github.com/openblack/bw1-decomp/blob/main/src/Lionhead/LH3DLib/development/LH3DCitadel.cpp)

### Compare with Drydock

Capture a frame with a camera block using
[Drydock's capture script](../drydock86/local/black-and-white/README.md).
Pass the resulting `.png.json` sidecar to the Bevy capture command. It uses
the observed position, target, horizontal field of view, and frame dimensions.

```sh
cargo run --locked -- --capture-land /path/to/black-and-white-142 Land2 \
  /tmp/drydock-land2.png.json /tmp/bevy-land2.png 14 3 idle
```

The optional hour, scene time in seconds, and villager mode fix the lighting,
water, and animation pose for a repeatable capture. They default to 17.4,
the sidecar's virtual time, and `idle`. Use `walk` to capture a walk pose.
Capture runs offscreen with GPU access and creates new PNGs outside the
installation. `--capture-land1` accepts the same arguments with the land
name omitted.

The Land 2 comparison used `land2-active/world.ddck`. The Land 1 views
used `land1-vortex/land1.ddck`. Drydock captured each view after 12
presentations at 800 × 600. The table gives the requested camera
values. Bevy uses the observed poses from the resulting sidecars.

| View | Position | Target | Horizontal FOV |
| --- | --- | --- | --- |
| Land 2 Norse settlement | 2630, 155, 1900 | 2660, 25, 2020 | 58° |
| Land 2 Norse citadel | 2605, 206, 1875 | 2518, 119, 1790 | 58° |
| Coast | 1600, 130, 2200 | 1440, 20, 2080 | 58° |
| Village | 1770, 83, 2610 | 1850, 15, 2710 | 58° |
| Hills | 2530, 160, 3010 | 2400, 30, 3180 | 63° |
| Norse town centre | 1835, 90, 2585 | 1825, 12, 2693 | 58° |
| Aztec village | 2420, 240, 2455 | 2460, 70, 2550 | 60° |
| Norse villagers close-up | 1782, 38, 2673 | 1774, 31, 2660 | 50° |

## Audit an installation

Run the read-only audit from the repository root:

```sh
cargo run --locked -- --audit-install /path/to/black-and-white-142
cargo run --locked -- --audit-install /path/to/black-and-white-142 --json
```

The audit inventories installed files by extension, checks compiled quest
headers, and counts commands in campaign, playground, online, and development
map files. It decodes the terrain referenced by each source and feeds recognized
placement records through the viewer's decoder. A resolved placement has an
asset mapping and a valid mesh header. Filtered placements are types the
viewer skips within a recognized command. Unverified placements have missing
or unreadable input. Inventory-only calls are counted by command name.

The JSON output includes per-map counts, terrain errors, and the first decoding
error for each rejected command. See the [CHL format notes](https://github.com/openblack/openblack/wiki/Challenge-File-%28.chl%29)
for the quest header fields. This is a static data audit. It does not
execute map commands or compiled quests.

## Run

Install Rust 1.98 or newer and use a graphical session with a GPU supported by
Bevy. From the repository root, run:

```sh
cargo run --locked
```

| Input | Action |
| --- | --- |
| W, A, S, D | Pan |
| Middle mouse drag | Orbit |
| Scroll | Zoom |
| Right click near a grove | Spend 24 favor to water it |
| Left click near a grove | Send the companion to harvest and deliver |

The bright fruit marker appears when a grove is ready. Favor replenishes over
time. Deliver 12 grain to meet the village's seasonal target.

## Inspect an installed copy of Black & White

```sh
cargo run --locked -- --inspect-install /path/to/black-and-white-142
```

This command walks the installation's `Data/Landscape` directory and checks
the supported `.lnd` headers and minimum section sizes. It reports terrain
block, material, country, and preview texture counts. It opens files read-only.
The prototype's terrain and models are generated in Rust and require no
installation. The inspector reads header metadata only.

The format reference is [openblack's Land Island documentation](https://github.com/openblack/openblack/wiki/Land-Island-(.lnd)).
The adjacent [Drydock guide](../drydock86/local/black-and-white/README.md)
documents repeatable captures of the original game for reference.

## Implementation plan

1. **Foundation.** Set up a Bevy window, procedural terrain, a ground cursor,
   and camera controls. Add a separate, read-only inspector for the legacy
   installation. Implemented.
2. **Playable loop.** Link favor, rainfall, crop growth, companion orders, and
   village deliveries. Ship one original island and a seasonal goal.
   Implemented.
3. **Village simulation.** Add villagers with jobs, pathfinding, construction,
   and competing demands for supplies. Extend companion behavior as the
   settlement grows.
4. **Campaign foundation.** Add save/load, data-driven original scenarios, and
   progression across regions. Give milestones and abilities sound and
   animation, then tune the pacing through playtests.

## Verify

```sh
cargo fmt --check
cargo test --locked
cargo run --locked -- --smoke-test
```

The smoke test opens the same game window and automatically exits after 120
updates. It requires a graphical session. The Land 2 physics smoke test runs
headlessly against a local installation.

```sh
RUST_BW1_LAND2_INSTALL=/path/to/black-and-white-142 \
  cargo test --locked real_land2_rock_topples_trees -- --ignored --nocapture
RUST_BW1_LAND2_INSTALL=/path/to/black-and-white-142 \
  cargo test --locked land2_residents_supply_villages_and_put_out_a_fire -- --ignored --nocapture
```

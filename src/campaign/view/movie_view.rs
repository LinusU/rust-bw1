//! Plays the movies scripts ask for.
//!
//! The movies are Bink video without sound, which an installed `ffmpeg`
//! decodes into frames down a pipe. Without it the screen stays black for
//! a moment instead. The scripts wait while a movie plays.

use std::{
    fs::File,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Mutex, PoisonError,
        mpsc::{Receiver, TryRecvError, sync_channel},
    },
    thread,
    time::Duration,
};

use bevy::{
    asset::RenderAssetUsages,
    image::ImageSampler,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

use super::Game;
use crate::spell_effects::find_file;

/// How many frames are decoded ahead of the one on screen.
const AHEAD: usize = 8;

/// The file of each movie scripts ask for by number.
fn file_of(id: i32) -> Option<&'static str> {
    match id {
        // The coming of the god, as the prayers by the sea are answered.
        1 => Some("Data/INTRO.bik"),
        // The creature's fall into the volcano.
        2 => Some("Data/Spells/fall/fall.bik"),
        _ => None,
    }
}

struct Header {
    width: u32,
    height: u32,
    rate: f64,
}

fn read_header(path: &Path) -> io::Result<Header> {
    let mut bytes = [0; 36];
    File::open(path)?.read_exact(&mut bytes)?;
    let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let (width, height) = (word(20), word(24));
    let rate = f64::from(word(28)) / f64::from(word(32).max(1));
    if &bytes[..3] != b"BIK"
        || !(1..=4096).contains(&width)
        || !(1..=4096).contains(&height)
        || rate <= 0.0
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a Bink movie",
        ));
    }
    Ok(Header {
        width,
        height,
        rate,
    })
}

struct Playing {
    id: i32,
    decoder: Child,
    /// Only to be shared between threads; nothing else takes the lock.
    frames: Mutex<Receiver<Vec<u8>>>,
    rate: f64,
    /// When it began, in real seconds.
    began: f64,
    shown: u64,
    image: Handle<Image>,
    screen: Entity,
}

impl Drop for Playing {
    fn drop(&mut self) {
        // It may have finished by itself.
        let _ = self.decoder.kill();
        let _ = self.decoder.wait();
    }
}

#[derive(Resource)]
pub(super) struct MovieView {
    install: PathBuf,
    playing: Option<Playing>,
    /// A movie that would not play, so that it is not tried every frame.
    failed: Option<(i32, f64)>,
}

impl MovieView {
    pub(super) fn new(install: &Path) -> Self {
        Self {
            install: install.to_owned(),
            playing: None,
            failed: None,
        }
    }

    /// Whether a movie is on, during which the game stands still.
    pub(super) fn playing(&self) -> bool {
        self.playing.is_some()
    }
}

/// Starts decoding movie `id` from `from` seconds in.
fn start(install: &Path, id: i32, from: f64) -> io::Result<(Header, Child, Receiver<Vec<u8>>)> {
    let path = file_of(id)
        .and_then(|file| find_file(install, file))
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such movie"))?;
    let header = read_header(&path)?;
    let mut decoder = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-ss",
            &format!("{from:.3}"),
            "-i",
        ])
        .arg(&path)
        .args(["-f", "rawvideo", "-pix_fmt", "rgba", "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let mut output = decoder.stdout.take().expect("asked for a pipe");
    let size = (header.width * header.height * 4) as usize;
    let (send, frames) = sync_channel(AHEAD);
    thread::spawn(move || {
        loop {
            let mut frame = vec![0; size];
            if output.read_exact(&mut frame).is_err() || send.send(frame).is_err() {
                break;
            }
        }
    });
    Ok((header, decoder, frames))
}

fn frame_image(width: u32, height: u32, pixels: Vec<u8>) -> Image {
    let mut image = Image::new(
        Extent3d {
            width,
            height,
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

/// Puts the movie the world is showing on the screen.
pub(super) fn show_movie(
    mut commands: Commands,
    mut game: ResMut<Game>,
    mut view: ResMut<MovieView>,
    mut images: ResMut<Assets<Image>>,
    time: Res<Time<Real>>,
    keys: Res<ButtonInput<KeyCode>>,
) {
    let world = game.campaign.world();
    let wanted = world.movie;
    let now = time.elapsed_secs_f64();
    let view = &mut *view;
    if let Some(playing) = &view.playing
        && wanted.is_none_or(|(id, _)| id != playing.id)
    {
        commands.entity(playing.screen).despawn();
        view.playing = None;
    }
    let Some((id, at)) = wanted else {
        view.failed = None;
        return;
    };
    // A paused game shows the movie as far as it has got.
    let still = game.paused;
    if view.playing.is_none() {
        if view.failed == Some((id, at)) {
            return;
        }
        let from = if still { world.time - at } else { 0.0 };
        let (header, decoder, frames) = match start(&view.install, id, from) {
            Ok(started) => started,
            Err(error) => {
                eprintln!("Movie {id} unavailable: {error}");
                view.failed = Some((id, at));
                return;
            }
        };
        let (width, height) = (header.width, header.height);
        let image = images.add(frame_image(
            width,
            height,
            vec![0; (width * height * 4) as usize],
        ));
        // The picture keeps its shape within black borders.
        let screen = commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    width: percent(100),
                    height: percent(100),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BackgroundColor(Color::BLACK),
                GlobalZIndex(10),
            ))
            .with_child((
                Node {
                    width: percent(100),
                    max_height: percent(100),
                    aspect_ratio: Some(width as f32 / height as f32),
                    ..default()
                },
                ImageNode::new(image.clone()),
            ))
            .id();
        view.playing = Some(Playing {
            id,
            decoder,
            frames: Mutex::new(frames),
            rate: header.rate,
            began: now,
            shown: 0,
            image,
            screen,
        });
    }
    let Some(playing) = &mut view.playing else {
        return;
    };
    // Pausing holds the picture where it is.
    if still && playing.shown > 0 {
        playing.began += time.delta_secs_f64();
    }
    let due = ((now - playing.began) * playing.rate) as u64 + 1;
    let frames = playing
        .frames
        .get_mut()
        .unwrap_or_else(PoisonError::into_inner);
    let mut latest = None;
    let mut ended = keys.just_pressed(KeyCode::Escape);
    while playing.shown < due {
        let next = if still && playing.shown == 0 {
            // Wait, so that a captured picture has its frame.
            frames
                .recv_timeout(Duration::from_secs(10))
                .map_err(|_| TryRecvError::Disconnected)
        } else {
            frames.try_recv()
        };
        match next {
            Ok(frame) => {
                latest = Some(frame);
                playing.shown += 1;
            }
            Err(TryRecvError::Empty) => break,
            Err(TryRecvError::Disconnected) => {
                ended = true;
                break;
            }
        }
    }
    if let Some(pixels) = latest
        && let Some(mut image) = images.get_mut(&playing.image)
    {
        image.data = Some(pixels);
    }
    if ended {
        commands.entity(playing.screen).despawn();
        view.playing = None;
        game.campaign.host.world.movie = None;
    }
}

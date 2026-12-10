//! The hand demonstrations scripts show, replayed from the recordings in
//! `Data/HandDemo`.
//!
//! A recording is a run of 124-byte records, one a frame: where the camera
//! was and what it looked at, where the mouse was on the screen, whether a
//! button was down, and a mark where the script may stop it to talk.

use std::{fs, io, path::Path, sync::Arc};

use bevy::math::{Vec2, Vec3};

use crate::spell_effects::find_file;

/// Bytes to a record.
const RECORD: usize = 124;
/// The longest a demonstration waits at a mark for its script, in seconds,
/// so that a script that never asks cannot stop it for good.
const PATIENCE: f32 = 30.0;

#[derive(Clone, Copy, Debug)]
pub struct Frame {
    /// Milliseconds since the first record.
    at: f64,
    pub camera: Vec3,
    pub focus: Vec3,
    /// Across and down the screen, from 0 to 1.
    pub mouse: Vec2,
    pub held: bool,
    marked: bool,
}

#[derive(Debug)]
pub struct Recording {
    frames: Vec<Frame>,
    /// When each stretch of marked records begins.
    marks: Vec<f64>,
}

impl Recording {
    pub fn parse(bytes: &[u8]) -> io::Result<Self> {
        if bytes.is_empty() || !bytes.len().is_multiple_of(RECORD) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "not a hand demonstration",
            ));
        }
        let mut first = None;
        let frames: Vec<Frame> = bytes
            .chunks_exact(RECORD)
            .map(|record| {
                let word = |i: usize| u32::from_le_bytes(record[i * 4..][..4].try_into().unwrap());
                let float = |i: usize| f32::from_bits(word(i));
                let point = |i: usize| Vec3::new(float(i), float(i + 1), float(i + 2));
                let time = word(24);
                let first = *first.get_or_insert(time);
                Frame {
                    at: f64::from(time.saturating_sub(first)),
                    mouse: Vec2::new(float(13), float(14)),
                    camera: point(15),
                    focus: point(18),
                    held: word(21) != 0,
                    marked: word(23) != 0,
                }
            })
            .collect();
        let marks = frames
            .iter()
            .enumerate()
            .filter(|(i, frame)| frame.marked && (*i == 0 || !frames[i - 1].marked))
            .map(|(_, frame)| frame.at)
            .collect();
        Ok(Self { frames, marks })
    }

    pub fn read(install: &Path, name: &str) -> io::Result<Self> {
        let file = format!("Data/HandDemo/{name}.hnd");
        let path = find_file(install, &file).ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, format!("no demonstration {name}"))
        })?;
        Self::parse(&fs::read(path)?)
    }
}

/// A demonstration under way.
#[derive(Debug)]
pub struct HandDemo {
    recording: Arc<Recording>,
    /// Milliseconds into the recording.
    at: f64,
    /// The next mark the script has yet to pass.
    mark: usize,
    /// Whether it stops at each mark until the script asks for it.
    pauses: bool,
    /// Seconds stopped at the current mark.
    waited: f32,
}

impl HandDemo {
    pub fn new(recording: Recording, pauses: bool) -> Self {
        Self {
            recording: Arc::new(recording),
            at: 0.0,
            mark: 0,
            pauses,
            waited: 0.0,
        }
    }

    pub fn advance(&mut self, seconds: f32) {
        let mut at = self.at + f64::from(seconds) * 1000.0;
        if self.pauses
            && let Some(&mark) = self.recording.marks.get(self.mark)
            && at >= mark
        {
            self.waited += seconds;
            if self.waited < PATIENCE {
                at = mark;
            } else {
                self.mark += 1;
                self.waited = 0.0;
            }
        }
        self.at = at;
    }

    /// Whether the next mark has been reached, passing it if so. With none
    /// left there is nothing to wait for.
    pub fn take_mark(&mut self) -> bool {
        let Some(&mark) = self.recording.marks.get(self.mark) else {
            return true;
        };
        let reached = self.at >= mark;
        if reached {
            self.mark += 1;
            self.waited = 0.0;
        }
        reached
    }

    pub fn finished(&self) -> bool {
        self.recording
            .frames
            .last()
            .is_none_or(|last| self.at >= last.at)
    }

    /// The record being shown.
    pub fn frame(&self) -> Frame {
        let frames = &self.recording.frames;
        let next = frames.partition_point(|frame| frame.at <= self.at);
        frames[next.saturating_sub(1)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records a tenth of a second apart, marked where `marked` says.
    fn recording(marked: &[bool]) -> Recording {
        let bytes: Vec<u8> = marked
            .iter()
            .enumerate()
            .flat_map(|(i, &marked)| {
                let mut words = [0u32; RECORD / 4];
                words[15] = (i as f32).to_bits();
                words[23] = marked.into();
                words[24] = 5000 + i as u32 * 100;
                words.into_iter().flat_map(u32::to_le_bytes)
            })
            .collect();
        Recording::parse(&bytes).unwrap()
    }

    #[test]
    fn stops_at_each_mark_until_asked() {
        let mut demo = HandDemo::new(recording(&[false, false, true, true, false]), true);
        assert!(!demo.take_mark());
        demo.advance(1.0);
        assert_eq!(demo.frame().camera.x, 2.0);
        assert!(!demo.finished());
        assert!(demo.take_mark());
        demo.advance(1.0);
        assert!(demo.finished());
        assert_eq!(demo.frame().camera.x, 4.0);
    }

    #[test]
    fn runs_through_marks_when_not_pausing() {
        let mut demo = HandDemo::new(recording(&[false, true, false]), false);
        demo.advance(1.0);
        assert!(demo.finished());
        assert!(demo.take_mark());
    }
}

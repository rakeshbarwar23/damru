//! Not a Mac: no picture and no sound, only a clock that runs as a video would.

use std::cell::Cell;
use std::time::{Duration, Instant};

use raw_window_handle::HasWindowHandle;

use super::Place;

/// There's no picture to be seen here, and that's no fault.
pub const BLIND: bool = true;

/// How many players may wait beside the one that plays.
pub const SPARE: usize = 2;

pub struct Engine {
    /// Where it was when it last started, paused or moved, and since when it plays from there.
    at: Cell<f64>,
    since: Cell<Option<Instant>>,
    length: Option<f64>,
    speed: Cell<f64>,
    /// The first size in the list it was given.
    size: (u32, u32),
}

impl Engine {
    pub fn new(_window: &impl HasWindowHandle, _url: &str, list: Option<&str>, _ua: &str, listed: Option<Duration>) -> Result<Self, String> {
        let size = list.and_then(|l| l.split_once("RESOLUTION=")?.1.split([',', '\n']).next()?.split_once('x')).and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
        Ok(Self { at: Cell::new(0.0), since: Cell::new(None), length: listed.map(|d| d.as_secs_f64()), speed: Cell::new(1.0), size: size.unwrap_or((1920, 1080)) })
    }

    pub fn ready(&self) -> bool {
        true
    }

    pub fn wanted(&self) -> bool {
        self.since.get().is_some() && self.length.is_none_or(|l| self.position() < l)
    }

    pub fn waiting(&self) -> bool {
        false
    }

    pub fn play(&self) {
        if self.since.get().is_none() {
            self.since.set(Some(Instant::now()));
        }
    }

    pub fn brief(&self, _on: bool) {}

    pub fn hurry(&self, _secs: f64) -> bool {
        false
    }

    pub fn pause(&self) {
        self.at.set(self.position());
        self.since.set(None);
    }

    pub fn position(&self) -> f64 {
        let at = self.at.get() + self.since.get().map_or(0.0, |s| s.elapsed().as_secs_f64() * self.speed.get());
        self.length.map_or(at, |l| at.min(l))
    }

    pub fn duration(&self) -> Option<f64> {
        self.length
    }

    pub fn seek(&self, to: f64) {
        self.at.set(to);
        if self.since.get().is_some() {
            self.since.set(Some(Instant::now()));
        }
    }

    pub fn set_speed(&self, speed: f32) {
        self.seek(self.position());
        self.speed.set(speed.into());
    }

    pub fn loaded_to(&self) -> f64 {
        self.position() + 60.0
    }

    pub fn set_gain(&self, _gain: f32) {}

    pub fn place(&self, _place: Option<Place>) {}

    pub fn set_most(&self, _most: Option<(u32, u32)>) {}

    /// Dev hook: FLICK_FAKE_PICTURE has it say there's a picture, to look at the hole it shows in.
    pub fn picture(&self) -> Option<(u32, u32)> {
        std::env::var_os("FLICK_FAKE_PICTURE").map(|_| self.size)
    }

    pub fn set_fill(&self, _on: bool) {}

    /// Dev hook: two, with FLICK_FAKE_PICTURE.
    pub fn voices(&self) -> Vec<(String, bool)> {
        if self.picture().is_some() { vec![("English (US) original".into(), true), ("Hindi".into(), false)] } else { Vec::new() }
    }

    pub fn pick_voice(&self, _which: usize) {}

    pub fn error(&self) -> Option<String> {
        None
    }
}

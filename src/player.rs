//! What plays the video: Apple's own player (AVFoundation) on a Mac, which decodes on the
//! video hardware and keeps sound in step by itself, drawn in a view over the window; on
//! Windows its own player, whose pictures the interface draws. Elsewhere
//! a stand-in that only keeps time, so the interface runs and is tested without a Mac.

use std::time::{Duration, Instant};

use raw_window_handle::HasWindowHandle;

use crate::yt::Stream;

#[cfg(target_os = "macos")]
#[path = "player/avplayer.rs"]
mod engine;
#[cfg(windows)]
#[path = "player/winplayer.rs"]
mod engine;
#[cfg(not(any(target_os = "macos", windows)))]
#[path = "player/clock.rs"]
mod engine;
#[cfg(target_os = "macos")]
pub use engine::back_window;
#[cfg(windows)]
pub use engine::{paint, set_context};

/// Where the video is drawn, in window points from the top left: x, y, width, height.
pub type Place = [f64; 4];

/// How long 4K may take to start, and to go on once it has stopped for the network.
const STARTS_IN: Duration = Duration::from_secs(12);
const GOES_ON_IN: Duration = Duration::from_secs(6);
/// The most a Short starts with, wide and high.
pub const SMALL: (u32, u32) = (720, 1280);

/// After as many videos that didn't play in 4K, no more are tried by themselves.
const TRIES: u32 = 2;

/// A picture of more than 1080 lines, which has a list of its own (`yt::sharp`).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Sharp {
    lines: u32,
    /// The network didn't keep up: smaller sizes are in the list too.
    eased: bool,
}

/// How 4K goes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Going {
    Well,
    /// Not fast enough.
    Slow,
    /// Not at all.
    Not,
}

/// How 4K goes that was asked for `since` ago and has stood still for `still`.
fn going(error: bool, ready: bool, picture: bool, since: Duration, still: Duration) -> Going {
    match () {
        () if error || (!ready || !picture) && since > STARTS_IN => Going::Not,
        () if ready && picture && still > GOES_ON_IN => Going::Slow,
        () => Going::Well,
    }
}

/// A player that waits beside the one that plays.
struct Aside {
    id: String,
    engine: engine::Engine,
    /// It waits in more than 1080 lines, and the list it took that from.
    sharp: Option<Sharp>,
    list: Option<String>,
}

pub struct Player {
    engine: Option<engine::Engine>,
    /// Others, loaded and paused out of sight: the next Short and the one before, or the video
    /// pointed at.
    aside: Vec<Aside>,
    /// It starts once this much is loaded, seconds, rather than when it's sure not to stop.
    hurried: Option<f64>,
    /// The volume slider's position, 0..1.
    volume: f32,
    /// The slider goes by how loud it sounds, not by the signal.
    log_volume: bool,
    /// Where the video is to start, until it's ready to be moved there.
    start: Option<Duration>,
    /// The listed length, for before the player knows its own.
    listed: Option<Duration>,
    place: Option<Place>,
    /// No larger a picture than this, wide and high (`None`: what the network allows).
    most: Option<(u32, u32)>,
    /// How fast it plays; 1 is as made.
    speed: f32,
    /// How much louder than YouTube's level this one is, decibels, and whether that's evened out.
    loud: Option<f32>,
    even: bool,
    /// The picture fills its place, its edges cut off, rather than all of it showing.
    fill: bool,
    /// Paused before it could start.
    hold: bool,
    stream: Option<Stream>,
    /// The sizes the stream comes in, as YouTube lists them, once they're here.
    list: Option<String>,
    /// The lines wanted, 0 for whatever suits.
    wanted: u32,
    /// What plays, if it's more than 1080 lines, and since when.
    sharp: Option<Sharp>,
    since: Instant,
    /// Since when it stands still.
    still: Option<Instant>,
    /// This video isn't to be had in 4K, or only `eased`; and how many weren't.
    refused: bool,
    eased: bool,
    failures: u32,
    /// The voice picked, for when the stream is loaded again.
    voice: Option<String>,
    /// What `refresh` last went by.
    seen: (u32, bool, bool, bool),
    /// To be told: 4K was let go of.
    told: bool,
}

/// What evens out a video made `loud` decibels over YouTube's level: louder ones down all the
/// way, and quiet ones up, but not so far that what's hissing in them is.
fn evened(loud: Option<f32>) -> f32 {
    10f32.powf(-loud.unwrap_or(0.0).clamp(-6.0, 30.0) / 20.0)
}

/// How loud the slider's `volume` plays: a cube, about how the ear hears it.
fn gain(volume: f32, log: bool) -> f32 {
    let v = volume.clamp(0.0, 1.0);
    if log { v.powi(3) } else { v }
}

impl Player {
    pub fn new(volume: f32, log_volume: bool) -> Self {
        Self { engine: None, aside: Vec::new(), hurried: None, volume, log_volume, start: None, listed: None, place: None, most: None, speed: 1.0, loud: None, even: false, fill: false, hold: false, stream: None, list: None, wanted: 0, sharp: None, since: Instant::now(), still: None, refused: false, eased: false, failures: 0, voice: None, seen: Default::default(), told: false }
    }

    /// Plays `stream` in `window`, from `start`, in place of what played.
    pub fn load(&mut self, window: &impl HasWindowHandle, stream: &Stream, start: Option<Duration>) -> Result<(), String> {
        let list = self.list.take();
        self.stop();
        self.list = list;
        self.stream = Some(stream.clone());
        self.open(window, start)
    }

    fn open(&mut self, window: &impl HasWindowHandle, start: Option<Duration>) -> Result<(), String> {
        let Some(stream) = &self.stream else { return Ok(()) };
        (self.engine, self.place) = (None, None);
        (self.since, self.still) = (Instant::now(), None);
        self.listed = stream.video.duration.map(|s| Duration::from_secs(s.into()));
        self.loud = stream.loud;
        let waiting = self.aside.iter().position(|a| a.id == stream.video.id).map(|i| self.aside.remove(i));
        if let Some(list) = waiting.as_ref().and_then(|a| a.list.clone()) {
            self.list = Some(list);
        }
        let sharp = self.sharp();
        self.sharp = sharp.as_ref().map(|s| s.0);
        let engine = match waiting.filter(|a| a.sharp == self.sharp && a.engine.error().is_none()) {
            Some(a) => a.engine,
            None => engine::Engine::new(window, &stream.hls, sharp.as_ref().map(|s| s.1.as_str()), crate::yt::UA, self.listed)?,
        };
        engine.brief(false);
        engine.set_gain(self.gain());
        engine.set_fill(self.fill);
        engine.set_most(self.most);
        engine.set_speed(self.speed);
        self.start = start.filter(|s| !s.is_zero());
        if self.start.is_none() && !self.hold {
            engine.play();
        }
        self.engine = Some(engine);
        self.tick();
        Ok(())
    }

    /// Has `stream` loaded beside what plays, to start at once when it's asked for; `keep` are the
    /// only ones that stay so. `list`: the sizes it comes in, for one that isn't a Short, which
    /// waits in the quality it'll play in.
    pub fn get_ready(&mut self, window: &impl HasWindowHandle, stream: &Stream, list: Option<&str>, keep: &[&str]) {
        self.aside.retain(|a| keep.contains(&a.id.as_str()));
        let id = &stream.video.id;
        if engine::SPARE == 0 || self.is_aside(id) || self.stream.as_ref().is_some_and(|s| s.video.id == *id) {
            return;
        }
        if self.aside.len() >= engine::SPARE {
            self.aside.remove(0);
        }
        let sharp = list.filter(|_| self.failures < TRIES).and_then(|l| crate::yt::sharp(l, self.wanted, false));
        match engine::Engine::new(window, &stream.hls, sharp.as_ref().map(|s| s.1.as_str()), crate::yt::UA, stream.video.duration.map(|s| Duration::from_secs(s.into()))) {
            Ok(e) => {
                e.brief(true);
                e.set_most(if list.is_some() { self.most_here() } else { Some(SMALL) });
                self.aside.push(Aside { id: id.clone(), engine: e, sharp: sharp.map(|s| Sharp { lines: s.0, eased: false }), list: list.map(str::to_owned) });
            }
            Err(e) => log::warn!("player: {e}"),
        }
    }

    /// One more can wait beside.
    pub const fn has_room() -> bool {
        engine::SPARE > 0
    }

    pub fn is_aside(&self, id: &str) -> bool {
        self.aside.iter().any(|a| a.id == id)
    }

    /// Puts what plays beside, back at its start, rather than away.
    pub fn put_aside(&mut self) {
        let fine = self.error().is_none() && self.sharp.is_none() && self.start.is_none();
        if let (Some(e), Some(s)) = (self.engine.take_if(|_| fine && engine::SPARE > 0), &self.stream) {
            e.pause();
            e.seek(0.0);
            e.brief(true);
            if self.aside.len() >= engine::SPARE {
                self.aside.remove(0);
            }
            self.aside.push(Aside { id: s.video.id.clone(), engine: e, sharp: None, list: None });
        }
        self.stop();
    }

    /// Lets go of those beside, but for `but`, which is about to play.
    pub fn clear_aside(&mut self, but: &str) {
        self.aside.retain(|a| a.id == but);
    }

    /// The largest picture one got ready may have: a box of the lines wanted.
    fn most_here(&self) -> Option<(u32, u32)> {
        (self.wanted > 0).then(|| (self.wanted * 16 / 9, self.wanted))
    }

    /// Shows one of those beside there, and none of the others.
    pub fn show_aside(&self, which: Option<(&str, Place)>) {
        for a in &self.aside {
            a.engine.place(which.filter(|(w, _)| *w == a.id).map(|w| w.1));
        }
    }

    /// How much is to be loaded for it to start, seconds.
    pub fn set_hurried(&mut self, secs: f64) {
        self.hurried = Some(secs);
    }

    /// What's to play in more than 1080 lines, and its list; `None` if nothing is.
    fn sharp(&self) -> Option<(Sharp, String)> {
        let list = self.list.as_deref().filter(|_| !self.refused && self.failures < TRIES)?;
        let (lines, list) = crate::yt::sharp(list, self.wanted, self.eased)?;
        Some((Sharp { lines, eased: self.eased }, list))
    }

    /// Whether `stream` would be loaded twice if it were loaded now: it's wanted in 4K and may
    /// come in it, but its sizes aren't here yet.
    pub fn early(&self, stream: &Stream) -> bool {
        !self.is_aside(&stream.video.id) && self.list.is_none() && !self.refused && self.failures < TRIES && self.wanted > crate::yt::PLAIN && stream.files.iter().any(|f| f.lines > crate::yt::PLAIN)
    }

    pub fn set_list(&mut self, list: String) {
        self.list = Some(list);
    }

    /// The lines wanted of the picture. `asked`: by a click, so 4K gets another chance.
    pub fn set_wanted(&mut self, lines: u32, asked: bool) {
        self.wanted = lines;
        if asked {
            (self.refused, self.eased, self.failures) = (false, false, 0);
        }
    }

    /// Called every frame: goes over to 4K or back from it, where it was, if what plays isn't
    /// what's to.
    pub fn refresh(&mut self, window: &impl HasWindowHandle) -> Result<(), String> {
        let now = (self.wanted, self.eased, self.refused, self.list.is_some());
        if self.engine.is_none() || self.seen == now {
            return Ok(());
        }
        self.seen = now;
        if self.sharp().map(|s| s.0) == self.sharp {
            return Ok(());
        }
        let live = self.duration().is_none();
        let at = self.position();
        self.hold = if self.start.is_some() { self.hold } else { !self.engine.as_ref().is_some_and(engine::Engine::wanted) };
        self.open(window, (!live).then_some(at))
    }

    /// 4K was let go of since the last time this was asked.
    pub fn gave_up(&mut self) -> bool {
        std::mem::take(&mut self.told)
    }

    pub fn stop(&mut self) {
        self.engine = None;
        self.seen = Default::default();
        (self.start, self.listed, self.place) = (None, None, None);
        (self.stream, self.list, self.sharp, self.voice) = (None, None, None, None);
        (self.hold, self.refused, self.eased) = (false, false, false);
    }

    /// Called every frame: moves a video that has become ready to where it's to start, and
    /// watches over one in 4K.
    pub fn tick(&mut self) {
        let Some(e) = &self.engine else { return };
        if e.ready() {
            if let Some(name) = self.voice.as_ref().filter(|_| self.start.is_some())
                && let Some(i) = e.voices().iter().position(|(n, on)| n == name && !on)
            {
                e.pick_voice(i);
            }
            if let Some(at) = self.start.take() {
                e.seek(at.as_secs_f64());
                if !self.hold {
                    e.play();
                }
            }
        }
        if let Some(secs) = self.hurried
            && self.start.is_none()
            && e.hurry(secs)
        {
            // Once: should the network stop it later, it waits as any does.
            self.hurried = None;
        }
        let Some(sharp) = self.sharp else { return };
        if e.wanted() && e.waiting() {
            self.still.get_or_insert_with(Instant::now);
        } else {
            self.still = None;
        }
        let picture = e.picture().is_some_and(|(w, h)| w > 0 && h > 0);
        match going(e.error().is_some(), e.ready(), picture || engine::BLIND, self.since.elapsed(), self.still.map_or(Duration::ZERO, |s| s.elapsed())) {
            Going::Well => {}
            Going::Slow => self.eased = true,
            Going::Not => {
                log::warn!("player: no {} lines here: {}", sharp.lines, e.error().map_or_else(|| "it doesn't start".into(), crate::ui::without_urls));
                (self.refused, self.told) = (true, true);
                self.failures += 1;
            }
        }
    }

    pub fn loaded(&self) -> bool {
        self.engine.is_some()
    }

    /// Moving pictures: neither paused nor waiting for the network.
    pub fn playing(&self) -> bool {
        self.start.is_none() && self.engine.as_ref().is_some_and(|e| e.wanted() && !e.waiting())
    }

    /// It would play, but waits for the network.
    pub fn waiting(&self) -> bool {
        self.engine.as_ref().is_some_and(|e| if self.start.is_some() { !self.hold } else { e.wanted() && e.waiting() })
    }

    pub fn play(&mut self) {
        self.hold = false;
        // One still to be moved to its start plays once it's there.
        if self.start.is_none()
            && let Some(e) = &self.engine
        {
            e.play();
        }
    }

    pub fn pause(&mut self) {
        self.hold = true;
        if let Some(e) = &self.engine {
            e.pause();
        }
    }

    pub fn position(&self) -> Duration {
        let at = self.engine.as_ref().map_or(0.0, |e| e.position());
        self.start.unwrap_or_else(|| Duration::try_from_secs_f64(at).unwrap_or_default())
    }

    /// `None` for a live stream, or with nothing loaded.
    pub fn duration(&self) -> Option<Duration> {
        let own = self.engine.as_ref()?.duration().and_then(|d| Duration::try_from_secs_f64(d).ok()).filter(|d| !d.is_zero());
        own.or(self.listed)
    }

    pub fn seek(&mut self, at: Duration) {
        let at = self.duration().map_or(at, |d| at.min(d));
        match &self.engine {
            Some(_) if self.start.is_some() => self.start = Some(at),
            Some(e) => e.seek(at.as_secs_f64()),
            None => {}
        }
    }

    /// Played to its end.
    pub fn ended(&self) -> bool {
        self.start.is_none() && self.engine.as_ref().is_some_and(|e| !e.wanted() && e.duration().is_some_and(|d| d > 0.0 && e.position() >= d - 0.3))
    }

    /// Why it can't play, if it can't.
    pub fn error(&self) -> Option<String> {
        // 4K that fails is let go of first.
        self.engine.as_ref().filter(|_| self.sharp.is_none())?.error()
    }

    /// The picture's size now, which follows the quality the network allows.
    pub fn picture(&self) -> Option<(u32, u32)> {
        self.engine.as_ref()?.picture().filter(|(w, h)| *w > 0 && *h > 0)
    }

    /// How far it's loaded, seconds.
    pub fn loaded_to(&self) -> f32 {
        self.engine.as_ref().map_or(0.0, |e| e.loaded_to() as f32)
    }

    pub fn speed(&self) -> f32 {
        self.speed
    }

    pub fn set_speed(&mut self, speed: f32) {
        self.speed = speed;
        if let Some(e) = &self.engine {
            e.set_speed(speed);
        }
    }

    /// Keeps the picture to `most`, wide and high.
    pub fn set_most(&mut self, most: Option<(u32, u32)>) {
        if self.most != most {
            self.most = most;
            if let Some(e) = &self.engine {
                e.set_most(most);
            }
        }
    }

    pub fn volume(&self) -> f32 {
        self.volume
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = volume.clamp(0.0, 1.0);
        self.apply_volume();
    }

    /// Which way the slider goes. It moves, so what plays stays as loud as it was.
    pub fn set_log_volume(&mut self, on: bool) {
        if on != self.log_volume {
            self.volume = if on { self.volume.cbrt() } else { self.volume.powi(3) };
        }
        self.log_volume = on;
        self.apply_volume();
    }

    fn apply_volume(&self) {
        if let Some(e) = &self.engine {
            e.set_gain(self.gain());
        }
    }

    fn gain(&self) -> f32 {
        let g = gain(self.volume, self.log_volume);
        if self.even { (g * evened(self.loud)).min(1.0) } else { g }
    }

    /// Whether videos made louder or quieter than the rest play as loud as they do.
    pub fn set_even(&mut self, on: bool) {
        self.even = on;
        self.apply_volume();
    }

    pub fn set_fill(&mut self, on: bool) {
        self.fill = on;
        if let Some(e) = &self.engine {
            e.set_fill(on);
        }
    }

    /// The languages its sound comes in, and which one plays.
    pub fn voices(&self) -> Vec<(String, bool)> {
        self.engine.as_ref().filter(|e| e.ready()).map(engine::Engine::voices).unwrap_or_default()
    }

    pub fn pick_voice(&mut self, which: usize) {
        self.voice = self.voices().into_iter().nth(which).map(|(name, _)| name);
        if let Some(e) = &self.engine {
            e.pick_voice(which);
        }
    }

    /// Puts the picture there, or out of sight (`None`); the sound plays on either way.
    pub fn show_at(&mut self, place: Option<Place>) {
        if self.place != place {
            self.place = place;
            if let Some(e) = &self.engine {
                e.place(place);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_slider_reaches_silence_and_full_volume_either_way() {
        for log in [true, false] {
            assert_eq!((gain(0.0, log), gain(1.0, log), gain(2.0, log)), (0.0, 1.0, 1.0));
        }
        assert_eq!(gain(0.5, false), 0.5);
        assert!(gain(0.5, true) < 0.2);
    }

    #[test]
    fn changing_how_the_slider_goes_keeps_the_loudness() {
        let mut p = Player::new(0.5, false);
        p.set_log_volume(true);
        assert!((gain(p.volume(), true) - 0.5).abs() < 0.001);
        p.set_log_volume(true);
        assert!((gain(p.volume(), true) - 0.5).abs() < 0.001);
        p.set_log_volume(false);
        assert!((p.volume() - 0.5).abs() < 0.001);
    }

    #[test]
    fn videos_are_evened_out_to_youtubes_level() {
        assert_eq!((evened(None), evened(Some(0.0))), (1.0, 1.0));
        assert!((evened(Some(6.0)) - 0.501).abs() < 0.01);
        assert!((evened(Some(-20.0)) - 1.995).abs() < 0.01, "a very quiet one only so far");
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    #[test]
    fn the_next_waits_beside_and_the_last_goes_there() {
        let named = |id: &str| Stream { video: crate::model::Video { id: id.into(), duration: Some(20), ..Default::default() }, ..stream(20) };
        let mut p = Player::new(1.0, true);
        p.load(&NoWindow, &named("a"), None).unwrap();
        p.get_ready(&NoWindow, &named("a"), None, &["b"]);
        assert!(!p.is_aside("a"), "it plays");
        p.get_ready(&NoWindow, &named("b"), None, &["b"]);
        assert!(p.is_aside("b"));
        p.put_aside();
        p.load(&NoWindow, &named("b"), None).unwrap();
        assert!(p.playing() && p.is_aside("a") && !p.is_aside("b") && p.position() < Duration::from_secs(1));
        p.get_ready(&NoWindow, &named("c"), None, &["a", "c"]);
        assert!(p.is_aside("a") && p.is_aside("c"));
        p.get_ready(&NoWindow, &named("d"), None, &["d"]);
        assert!(!p.is_aside("a") && p.is_aside("d"), "only those near stay");
    }

    struct NoWindow;

    impl HasWindowHandle for NoWindow {
        fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
            Err(raw_window_handle::HandleError::Unavailable)
        }
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    fn stream(secs: u32) -> Stream {
        Stream { video: crate::model::Video { duration: Some(secs), ..Default::default() }, hls: String::new(), tracks: Vec::new(), board: None, loud: None, files: Vec::new() }
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    #[test]
    fn a_video_starts_where_asked_pauses_and_ends() {
        let secs = Duration::from_secs;
        let mut p = Player::new(1.0, true);
        assert!(!p.loaded() && !p.playing() && p.duration().is_none());
        p.load(&NoWindow, &stream(60), Some(secs(20))).unwrap();
        assert!(p.playing() && p.position() >= secs(20) && p.position() < secs(25));
        p.pause();
        assert!(!p.playing() && !p.ended());
        p.seek(secs(500));
        assert_eq!(p.position(), secs(60));
        assert!(p.ended());
        p.stop();
        assert!(!p.loaded() && p.position().is_zero());
    }

    #[cfg(not(any(target_os = "macos", windows)))]
    #[test]
    fn going_over_to_4k_keeps_the_place_and_the_pause() {
        let secs = Duration::from_secs;
        let list = "#EXTM3U\n#EXT-X-STREAM-INF:CODECS=\"vp09.00.50\",RESOLUTION=3840x2160\nhttps://v/2160\n";
        let mut s = stream(600);
        s.files.push(crate::yt::File { itag: 313, url: String::new(), bytes: 1, lines: 2160, fps: 30, codec: crate::yt::Codec::Vp9, hdr: false, webm: true, original: true, bitrate: 1, track: None });
        let mut p = Player::new(1.0, true);
        assert!(!p.early(&s));
        p.load(&NoWindow, &s, Some(secs(100))).unwrap();
        p.set_list(list.into());
        p.refresh(&NoWindow).unwrap();
        assert_eq!(p.sharp, None);
        p.pause();
        p.set_wanted(2160, true);
        p.refresh(&NoWindow).unwrap();
        assert_eq!(p.sharp, Some(Sharp { lines: 2160, eased: false }));
        assert!(!p.playing() && !p.waiting() && p.position() >= secs(100) && p.position() < secs(102));
        p.play();
        assert!(p.playing());
        // It doesn't play here: on in 1080p.
        (p.refused, p.told, p.failures) = (true, true, 1);
        p.refresh(&NoWindow).unwrap();
        assert!(p.sharp.is_none() && p.playing() && p.position() >= secs(100) && p.gave_up() && !p.gave_up());
        // The next one is tried again, once, and a click always is.
        p.stop();
        assert!(p.early(&s));
        p.failures = TRIES;
        assert!(!p.early(&s));
        p.set_wanted(2160, true);
        assert!(p.early(&s));
        p.set_wanted(1080, true);
        assert!(!p.early(&s));
    }

    #[test]
    fn four_k_that_doesnt_go_is_noticed() {
        let secs = Duration::from_secs;
        let zero = Duration::ZERO;
        assert_eq!(going(false, false, false, secs(5), zero), Going::Well);
        assert_eq!(going(false, false, false, secs(13), zero), Going::Not);
        assert_eq!(going(false, true, false, secs(13), zero), Going::Not, "sound over black");
        assert_eq!(going(true, true, true, secs(1), zero), Going::Not);
        assert_eq!(going(false, true, true, secs(900), secs(3)), Going::Well);
        assert_eq!(going(false, true, true, secs(900), secs(7)), Going::Slow);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn no_window_is_an_error() {
        let s = Stream { video: Default::default(), hls: "https://example.com/x.m3u8".into(), tracks: Vec::new(), board: None, loud: None, files: Vec::new() };
        assert!(Player::new(1.0, true).load(&NoWindow, &s, None).is_err());
    }
}

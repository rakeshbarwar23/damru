//! Around the video that plays: what's after it and what was before, picking up where one was
//! left, the parts to skip, and its subtitles.

use std::sync::Mutex;

use super::App;
use crate::backend::Req;
use crate::extras::{self, Board, KINDS, Line, Part, Track};
use crate::model::Video;

/// How long the next video waits at the end of one, seconds.
pub(super) const WAIT: f64 = 6.0;
/// How many videos are kept to go back to, and how many places to pick up at.
const BEFORE: usize = 50;
const PLACES_KEPT: usize = 300;
/// One left this near its start or end, seconds, starts over.
const EDGE: f32 = 15.0;

/// When it's to stop by itself.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Sleep {
    /// At this time on the app's clock.
    At(f64),
    /// With the video that plays.
    End,
}

/// What's known of the video that plays, besides its stream and details.
#[derive(Default)]
pub(super) struct Along {
    pub tracks: Vec<Track>,
    /// The subtitles picked, and their words once they're here.
    pub track: Option<Track>,
    pub lines: Vec<Line>,
    pub board: Option<Board>,
    pub parts: Vec<Part>,
    /// Where playback was a frame ago.
    before: Option<f32>,
    /// When it ended, on the app's clock.
    pub ended: Option<f64>,
    /// The next one was called off.
    pub stay: bool,
}

/// Where videos were left: id, seconds, and how long each is. The last one first.
static PLACES: Mutex<Vec<(String, u32, u32)>> = Mutex::new(Vec::new());

pub(super) fn load_places(saved: Option<String>) {
    *PLACES.lock().unwrap() = saved.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
}

pub(super) fn save_places() -> String {
    serde_json::to_string(&*PLACES.lock().unwrap()).unwrap_or_default()
}

/// How much of a video has been watched, 0 to 1, if it was left partway.
pub(super) fn watched(id: &str) -> Option<f32> {
    PLACES.lock().unwrap().iter().find(|(p, ..)| p == id).map(|(_, at, all)| *at as f32 / (*all).max(1) as f32)
}

/// The place `id` was left at is forgotten, or all of them.
pub(super) fn forget_places(id: Option<&str>) {
    PLACES.lock().unwrap().retain(|p| id.is_some_and(|id| p.0 != id));
}

fn left_at(id: &str) -> Option<u32> {
    PLACES.lock().unwrap().iter().find(|(p, ..)| p == id).map(|(_, at, _)| *at)
}

fn leave(places: &mut Vec<(String, u32, u32)>, id: &str, at: f32, total: f32) {
    let worth = at > EDGE && at < total - EDGE.max(total * 0.04);
    if worth && let Some(p) = places.first_mut().filter(|p| p.0 == id) {
        (p.1, p.2) = (at as u32, total as u32);
        return;
    }
    places.retain(|p| p.0 != id);
    if worth {
        places.insert(0, (id.to_owned(), at as u32, total as u32));
        places.truncate(PLACES_KEPT);
    }
}

impl App {
    /// Where `video` starts when nothing else is asked: where it was left.
    pub(super) fn resume_at(video: &Video) -> Option<u32> {
        // A Short always starts at its start.
        left_at(&video.id).filter(|_| !video.short)
    }

    /// The stream's here: its subtitles, and the parts to skip.
    pub(super) fn go_along(&mut self, stream: &crate::yt::Stream) {
        self.along.tracks = stream.tracks.clone();
        self.along.board = stream.board.clone();
        if self.captions {
            let track = extras::track_for(&self.along.tracks, &self.caption_lang).cloned();
            self.ask_lines(track);
        }
        self.ask_parts();
    }

    pub(super) fn ask_parts(&mut self) {
        if self.skips.contains(&true)
            && !self.shorts.on
            && let Some(v) = &self.video
        {
            self.backend.request(Req::Parts { id: v.id.clone(), ask: self.asks });
        }
    }

    fn ask_lines(&mut self, track: Option<Track>) {
        self.along.lines.clear();
        self.along.track = track.clone();
        if let Some(track) = track {
            self.backend.request(Req::Lines { track, ask: self.asks });
        }
    }

    pub(super) fn on_lines(&mut self, track: &Track, found: Option<Vec<Line>>) {
        if self.along.track.as_ref() != Some(track) {
            return;
        }
        match found {
            Some(l) => self.along.lines = l,
            None => {
                self.along.track = None;
                self.toast(crate::tr!("captions-failed"));
            }
        }
    }

    /// Subtitles in `track`, or none; so for the videos after it too.
    pub(super) fn pick_captions(&mut self, track: Option<Track>) {
        self.captions = track.is_some();
        if let Some(t) = &track {
            self.caption_lang.clone_from(&t.lang);
        }
        self.ask_lines(track);
    }

    pub(super) fn toggle_captions(&mut self) {
        if self.along.track.is_some() {
            self.pick_captions(None);
        } else if let Some(t) = extras::track_for(&self.along.tracks, &self.caption_lang).cloned() {
            self.captions = true;
            self.ask_lines(Some(t));
        } else if self.video.is_some() {
            self.toast(crate::tr!("captions-none"));
        }
    }

    /// What's next: the queue's first, else the first related one not just seen.
    pub(super) fn upcoming(&self) -> Option<&Video> {
        if self.shorts.on {
            return self.shorts.after();
        }
        self.queue.first().or_else(|| self.mix.as_ref()?.after()).or_else(|| {
            let Some(Ok(d)) = &self.details else { return None };
            d.related.iter().find(|v| !v.live && v.mix.is_none() && !self.before.iter().any(|b| b.id == v.id))
        })
    }

    pub(super) fn play_next(&mut self) {
        if self.shorts.on {
            return self.short_step(true);
        }
        // Out of the queue as it plays.
        let Some(v) = self.upcoming().cloned() else { return };
        self.play_quietly(v);
    }

    /// Plays `v` where the last one did: in the corner or the mini player, not brought up.
    pub(super) fn play_quietly(&mut self, v: Video) {
        let (watching, settings) = (self.watching, self.settings_open);
        self.play_here(v, None);
        (self.watching, self.settings_open) = (watching, settings);
    }

    pub(super) fn has_previous(&self) -> bool {
        if self.shorts.on {
            return self.shorts.has_before();
        }
        !self.before.is_empty() || self.shown_position() > 5.0
    }

    /// The start of this one, or from there the one before it.
    pub(super) fn play_previous(&mut self) {
        if self.shorts.on {
            return self.short_step(false);
        }
        if self.shown_position() > 5.0 || self.before.is_empty() {
            self.seek(0.0);
            return;
        }
        if let Some(v) = self.before.pop() {
            let now = self.video.take();
            self.play_quietly(v);
            // To come back to with Next.
            if let Some(n) = now {
                self.queue.insert(0, n);
            }
        }
    }

    pub(super) fn add_to_queue(&mut self, v: Video, first: bool) {
        self.queue.retain(|q| q.id != v.id);
        if first {
            self.queue.insert(0, v);
        } else {
            self.queue.push(v);
        }
        self.toast(crate::tr!("queue-added"));
    }

    /// `video` gives way to another.
    pub(super) fn gone_by(&mut self) {
        if let Some(v) = self.video.take().filter(|v| !v.title.is_empty() && !v.short) {
            self.before.retain(|b| b.id != v.id);
            self.before.push(v);
            if self.before.len() > BEFORE {
                self.before.remove(0);
            }
        }
    }

    /// How long until it stops by itself, as the menu says it.
    pub(super) fn sleep_left(&self) -> Option<String> {
        match self.sleep? {
            Sleep::At(at) => Some(super::fmt_time((at - super::clock()).max(0.0).ceil() as u32)),
            Sleep::End => Some(crate::tr!("sleep-end").to_owned()),
        }
    }

    /// How long the next one waits: in a mix it comes at once, as music does.
    pub(super) fn wait(&self) -> f64 {
        if self.queue.is_empty() && self.mixing() { 0.0 } else { WAIT }
    }

    /// Whether the next video comes by itself.
    pub(super) fn goes_on(&self) -> bool {
        !self.shorts.on && !self.along.stay && !self.looping && self.sleep != Some(Sleep::End) && (self.autoplay || !self.queue.is_empty() || self.mixing()) && self.upcoming().is_some()
    }

    /// Once a frame, seen or not: notes the place, skips what's to be skipped, and goes on to
    /// the next at the end.
    pub(super) fn follow(&mut self, ctx: &egui::Context) {
        if let Some(Sleep::At(at)) = self.sleep {
            if super::clock() >= at {
                self.sleep = None;
                self.player.pause();
                // Nor does one that ended meanwhile go on.
                self.along.stay = true;
                self.toast(crate::tr!("sleep-done"));
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64((at - super::clock()).clamp(0.1, 1.0)));
            }
        }
        let Some(id) = self.current_id().map(str::to_owned).filter(|_| self.player.loaded()) else { return };
        let (at, total) = (self.player.position().as_secs_f32(), self.length());
        if self.player.ended() {
            leave(&mut PLACES.lock().unwrap(), &id, total, total);
            if self.shorts.on && self.short_over() {
                return;
            }
            if self.looping && self.length() > 0.0 {
                self.seek(0.0);
                self.player.play();
                return;
            }
            let clock = super::clock();
            let since = clock - *self.along.ended.get_or_insert(clock);
            if since < 0.5 && self.sleep == Some(Sleep::End) {
                self.sleep = None;
                self.along.stay = true;
            }
            if self.goes_on() {
                if since >= self.wait() {
                    self.play_next();
                } else {
                    ctx.request_repaint_after(std::time::Duration::from_millis(200));
                }
            }
            return;
        }
        self.along.ended = None;
        if !self.playing() || self.seek_drag.is_some() {
            return;
        }
        if total > 0.0 && at > 0.0 && !self.shorts.on {
            leave(&mut PLACES.lock().unwrap(), &id, at, total);
        }
        let before = self.along.before.replace(at).unwrap_or(-1.0);
        // Moved by hand, it's where it's wanted.
        if (before < 0.0 || at - before < 5.0 * self.player.speed().max(1.0))
            && let Some(p) = extras::ran_into(&self.along.parts, self.skips, before, at)
        {
            self.seek(p.end);
            self.along.before = Some(p.end);
            self.toast(crate::tr!("skip-done", what = kind_name(p.kind)));
        }
    }

    /// Playback goes on from `at`: nothing there has been run into.
    pub(super) fn moved_to(&mut self, at: f32) {
        self.along.before = Some(at + 0.01);
        self.along.ended = None;
        self.along.stay = false;
    }
}

/// What a kind of part is called, by its place in [`KINDS`].
pub(super) fn kind_name(kind: usize) -> &'static str {
    match KINDS.get(kind).copied() {
        Some("sponsor") => crate::tr!("skip-sponsor"),
        Some("selfpromo") => crate::tr!("skip-selfpromo"),
        Some("interaction") => crate::tr!("skip-interaction"),
        Some("intro") => crate::tr!("skip-intro"),
        _ => crate::tr!("skip-outro"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_is_kept_unless_near_the_start_or_the_end() {
        let mut p = Vec::new();
        leave(&mut p, "a", 100.0, 600.0);
        leave(&mut p, "b", 50.0, 600.0);
        leave(&mut p, "b", 51.0, 600.0);
        assert_eq!(p, [("b".into(), 51, 600), ("a".into(), 100, 600)]);
        leave(&mut p, "a", 590.0, 600.0);
        assert_eq!(p.len(), 1);
        leave(&mut p, "b", 3.0, 600.0);
        assert!(p.is_empty());
    }
}

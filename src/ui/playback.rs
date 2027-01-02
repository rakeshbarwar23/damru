//! Playing a video: asking for it, giving it to the player, pausing and seeking, and the
//! background and accent that follow its thumbnail.

use std::time::Duration;

use super::App;
use crate::backend::{Req, Resp};
use crate::link::Link;
use crate::media;
use crate::model::{Thumb, Video};

/// How far the skip buttons go, seconds.
const SKIP: f32 = 10.0;

impl App {
    /// The video playing, loading or paused.
    pub fn current(&self) -> Option<&Video> {
        self.video.as_ref()
    }

    /// What to call the video on the player bar: its title, or how getting it goes.
    pub(super) fn video_name(&self) -> &str {
        match &self.video {
            None => crate::tr!("player-nothing-playing"),
            Some(v) if !v.title.is_empty() => &v.title,
            Some(_) if self.video_error.is_some() => crate::tr!("video-failed"),
            Some(_) => crate::tr!("video-loading"),
        }
    }

    pub(super) fn current_id(&self) -> Option<&str> {
        self.video.as_ref().map(|v| v.id.as_str())
    }

    pub(super) fn playing(&self) -> bool {
        self.player.playing()
    }

    /// Asked for, or waiting for the network.
    pub(super) fn buffering(&self) -> bool {
        self.asked.is_some() || self.found.is_some() || self.player.waiting()
    }

    /// The video's length in seconds; 0 while it isn't known, and for a live stream.
    pub(super) fn length(&self) -> f32 {
        self.player.duration().map(|d| d.as_secs_f32()).or(self.video.as_ref().and_then(|v| v.duration).map(|d| d as f32)).unwrap_or(0.0)
    }

    /// Where the seek bars stand: a drag's place, else the player's.
    pub(super) fn shown_position(&self) -> f32 {
        let at = self.seek_drag.unwrap_or(self.player.position().as_secs_f32());
        let total = self.length();
        if total > 0.0 { at.min(total) } else { at }
    }

    pub(super) fn open_link(&mut self, link: Link) {
        match link {
            Link::Video { id, start } => self.play(Video { id, ..Default::default() }, start),
            Link::Short(id) => self.play(Video { thumbs: crate::browse::thumbs(&id), id, short: true, ..Default::default() }, None),
            Link::Channel(key) => self.go(super::Page::Channel(key)),
            Link::Playlist(id) => self.go(super::Page::Public { id, name: crate::tr!("playlist").to_owned() }),
        }
    }

    /// Plays `video` from `start`, in place of what plays, and brings it up. Back comes to where
    /// it was picked; going from Short to Short isn't going anywhere.
    pub(super) fn play(&mut self, video: Video, start: Option<u32>) {
        let from = self.spot();
        let on = from.video.as_ref().is_some_and(|v| v.id == video.id || v.short && video.short);
        if !on {
            self.leave(from);
        }
        self.play_here(video, start);
    }

    /// [`App::play`], with Back left as it is. Its details come with the answer.
    pub(super) fn play_here(&mut self, mut video: Video, start: Option<u32>) {
        self.mix_for(&mut video);
        if let Some(last) = self.viewing_over() {
            self.backend.request(Req::Account(last));
        }
        let short = |v: &Video| v.short && v.id != video.id;
        if video.short && self.video.as_ref().is_some_and(short) {
            self.player.put_aside();
        } else {
            self.player.stop();
        }
        if !video.short {
            self.player.clear_aside(&video.id);
        }
        self.player.set_hurried(if video.short { 0.8 } else { 1.5 });
        // Again after an error, it's the same one.
        if self.current_id() != Some(video.id.as_str()) {
            self.gone_by();
        }
        self.shorts_for(&video);
        self.queue.retain(|q| q.id != video.id);
        self.along = Default::default();
        self.corner_shut = false;
        self.wide_reading = false;
        let start = start.or_else(|| Self::resume_at(&video));
        self.asks += 1;
        (self.timed, self.lines_seen) = (Some(std::time::Instant::now()), 0);
        self.asked = Some((self.asks, start.map(|s| Duration::from_secs(s.into()))));
        self.found = None;
        self.video_error = None;
        self.seek_drag = None;
        self.details = None;
        self.talk = Default::default();
        self.description_open = false;
        self.qualities.clear();
        self.limit_quality();
        self.ask_details(&video.id);
        let id = video.id.clone();
        self.video = Some(video);
        match self.shorts.stream(&id) {
            Some(s) => self.on_video(self.asks, Ok(s)),
            None => self.backend.request(Req::Video { id, ask: self.asks }),
        }
        self.watching = true;
        self.settings_open = false;
    }

    /// The answers since the last frame, and what the system's media controls ask.
    pub(super) fn pump(&mut self, ctx: &egui::Context, frame: &eframe::Frame, now: f64) {
        while let Ok(resp) = self.ch.resp_rx.try_recv() {
            match resp {
                Resp::Video { ask, found } => self.on_video(ask, found),
                Resp::Qualities { ask, found, list } => {
                    if ask == self.asks {
                        self.qualities = found;
                        self.player.set_list(list);
                        self.limit_quality();
                    }
                }
                Resp::Lines { track, ask, found } => {
                    if ask == self.asks {
                        self.on_lines(&track, found);
                    }
                }
                Resp::Parts { ask, found } => {
                    if ask == self.asks {
                        self.along.parts = found;
                    }
                }
                Resp::Details { ask, found } => {
                    if ask == self.asks {
                        self.details = Some(*found);
                        self.match_youtube();
                    }
                }
                Resp::Comments { token, to, ask, found } => {
                    if ask == self.asks {
                        self.on_comments(&token, to.as_deref(), found);
                    }
                }
                Resp::Account(said) => self.on_account(said),
                Resp::Offers { id, found } => self.saving.on_offers(&id, found),
                Resp::Ahead { id, found, list } => self.on_ahead(&id, found, list),
                Resp::Suggest { typed, found } => self.suggest.on(typed, found),
                Resp::Names(found) => self.on_names(found),
                Resp::Mix { id, video, found } => self.on_mix(&id, &video, found),
                Resp::Colours { url, found } => self.glow.on_colours(url, found),
                Resp::Feed { all, found } => self.on_feed(all, found),
                Resp::List { page, ask, found } => self.on_list(&page, ask, found),
                Resp::Art { key, art } => {
                    if self.current_id() == Some(key.as_str())
                        && let Some(art) = art
                    {
                        self.show_art(art, now);
                    }
                }
            }
        }
        // Wanted in 4K, it waits for the list of its sizes, rather than start over a moment later.
        if let Some((stream, start)) = self.found.take_if(|(s, _)| !self.player.early(s))
            && let Err(e) = self.player.load(frame, &stream, start)
        {
            log::warn!("player: {e}");
            self.video_error = Some(e);
        }
        self.load_next(frame);
        self.player.tick();
        if let Some((w, h)) = self.player.picture().filter(|_| self.playing()) {
            // How soon, for the log: what makes videos start slowly is found by it.
            if let Some(t) = self.timed.take() {
                log::info!("player: plays after {} ms", t.elapsed().as_millis());
            }
            let lines = crate::yt::lines(w, h);
            if std::mem::replace(&mut self.lines_seen, lines) != lines {
                log::info!("player: {lines} lines at {:.1} s", self.shown_position());
            }
        }
        if let Err(e) = self.player.refresh(frame) {
            log::warn!("player: {e}");
            self.video_error = Some(e);
        }
        if self.player.gave_up() {
            self.toast(crate::tr!("video-no-4k"));
        }
        if self.video_error.is_none()
            && let Some(e) = self.player.error()
        {
            log::warn!("player: {}", super::without_urls(e.clone()));
            // One got ready long ago can have run out.
            if let Some(v) = &self.video {
                self.backend.stale(&v.id);
            }
            self.video_error = Some(e);
        }
        while let Ok(ev) = self.ch.media_rx.try_recv() {
            use souvlaki::MediaControlEvent as Ev;
            match ev {
                Ev::Play => self.set_playing(true),
                Ev::Pause | Ev::Stop => self.set_playing(false),
                Ev::Toggle => self.toggle(),
                Ev::Next => self.play_next(),
                Ev::Previous => self.play_previous(),
                Ev::Raise => self.show_window(ctx),
                Ev::Quit => self.quit(ctx),
                ev => {
                    if let Some(at) = media::seek_target(&ev, self.player.position(), Duration::from_secs_f32(self.length())) {
                        self.seek(at.as_secs_f32());
                    }
                }
            }
        }
        let cover = self.media_cover.lock().unwrap().take();
        if let Some((id, file)) = cover
            && self.current_id() == Some(id.as_str())
            && let Some(m) = &mut self.media
        {
            m.set_cover(&file);
        }
    }

    fn on_video(&mut self, ask: u64, found: Result<crate::yt::Stream, String>) {
        // An answer to an earlier request: another video has been picked since.
        let Some((_, start)) = self.asked.take_if(|(n, _)| *n == ask) else { return };
        match found {
            Ok(stream) => {
                self.backend.request(Req::Qualities { hls: stream.hls.clone(), ask });
                self.go_along(&stream);
                let mut video = stream.video.clone();
                // Its views and age, which only lists say.
                (video.info, video.short) = self.video.take().map(|v| (v.info, v.short)).unwrap_or_default();
                self.show_video(video);
                self.found = Some((stream, start));
            }
            Err(e) => self.video_error = Some(e),
        }
    }

    pub(super) fn ask_details(&mut self, id: &str) {
        self.details = None;
        self.backend.request(Req::Details { id: id.to_owned(), ask: self.asks });
    }

    /// The largest picture wanted from now on, `lines` (0: no limit).
    pub(super) fn set_quality(&mut self, lines: u32) {
        self.quality = lines;
        self.player.set_wanted(lines, true);
        self.limit_quality();
    }

    /// Has the player keep to the quality wanted, of those the video comes in.
    pub(super) fn limit_quality(&mut self) {
        // Shorts aren't made in more; and one starts small, to start at once.
        self.player.set_wanted(if self.shorts.on { self.quality.min(1080) } else { self.quality }, false);
        let small = (self.shorts.on && !self.shorts.whole).then_some(crate::player::SMALL);
        self.player.set_most(small.or_else(|| most(self.quality, &self.qualities)));
    }

    /// `video`'s details, now they're known: in the media controls, the background and the history.
    pub(super) fn show_video(&mut self, video: Video) {
        if let Some(m) = &mut self.media {
            m.set_video(&video.title, &video.channel, video.duration);
            m.start(self.asked.and_then(|(_, at)| at).unwrap_or_default());
        }
        if let Some(url) = video.art_url() {
            self.fetch_media_cover(video.id.clone(), url);
        }
        self.library.saw(video.clone(), crate::library::now());
        // Its view has no background to colour, and the next comes in a moment.
        let art = !video.short;
        self.video = Some(video);
        if art {
            self.request_art();
        }
    }

    /// Fetch the video's thumbnail for the background and accent, once.
    pub(super) fn request_art(&mut self) {
        let Some(video) = self.current() else { return };
        if self.art_key.as_deref() == Some(video.id.as_str()) {
            return;
        }
        let (key, url) = (video.id.clone(), video.art_url());
        self.art_key = Some(key.clone());
        self.backend.request(Req::Art { key, url });
    }

    pub(super) fn toggle(&mut self) {
        self.set_playing(!(self.playing() || self.player.waiting()));
    }

    pub(super) fn set_playing(&mut self, on: bool) {
        if !on {
            self.player.pause();
        } else if self.player.loaded() {
            if self.player.ended() {
                self.seek(0.0);
            }
            self.player.play();
        } else if let Some(v) = self.video.clone().filter(|_| self.asked.is_none()) {
            // It didn't load: another try.
            self.play(v, None);
        }
    }

    /// 10 seconds back, or on.
    pub(super) fn skip(&mut self, back: bool) {
        if self.length() > 0.0 {
            self.seek((self.shown_position() + if back { -SKIP } else { SKIP }).max(0.0));
        }
    }

    pub(super) fn seek(&mut self, at: f32) {
        // Nothing to move while a video is on its way, or after one that can't play.
        if !self.player.loaded() {
            self.seek_drag = None;
            return;
        }
        self.seek_wheel_seeked(at);
        self.moved_to(at);
        self.player.seek(Duration::try_from_secs_f32(at).unwrap_or_default());
    }

    pub(super) fn nudge_volume(&mut self, up: bool) {
        let step = self.volume_step as f32 / 100.0;
        self.player.set_volume(self.player.volume() + if up { step } else { -step });
    }

    /// Dev hook: a made-up video, `title|seconds|thumbnail's address`, played by the stand-in
    /// clock.
    pub(super) fn dev_play(&mut self, spec: &str) {
        let mut parts = spec.split('|');
        let title = parts.next().unwrap_or_default().to_owned();
        let duration = parts.next().and_then(|s| s.parse().ok()).or(Some(635));
        let thumbs = parts.next().map(|url| Thumb { url: url.to_owned(), width: 1280, height: 720 }).into_iter().collect();
        let video = Video { id: "dev-video".into(), title, channel: "Some channel".into(), duration, thumbs, ..Default::default() };
        self.found = Some((crate::yt::Stream { video: video.clone(), hls: String::new(), tracks: Vec::new(), board: None, loud: None, files: Vec::new() }, Some(Duration::from_secs(95))));
        self.show_video(video);
        self.watching = dev_watching();
    }
}

/// The largest picture to play for `wanted` lines (0: no limit) of a video that comes in
/// `has`: the largest that isn't over it, or the smallest there is. Before it's known what it
/// comes in, a box that size.
fn most(wanted: u32, has: &[crate::yt::Quality]) -> Option<(u32, u32)> {
    if wanted == 0 {
        return None;
    }
    let fits = has.iter().find(|q| q.lines <= wanted).or(has.last());
    Some(fits.map_or((wanted * 16 / 9, wanted), |q| (q.width, q.height)))
}

fn dev_watching() -> bool {
    super::dev_var("FLICK_WATCH") != Some("0")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_quality_wanted_is_kept_to_as_near_as_there_is() {
        let has = [(1080, 608, 1080), (480, 270, 480)].map(|(lines, width, height)| crate::yt::Quality { lines, width, height });
        assert_eq!(most(0, &has), None);
        assert_eq!(most(1080, &has), Some((608, 1080)), "one on its side");
        assert_eq!(most(720, &has), Some((270, 480)));
        assert_eq!(most(360, &has), Some((270, 480)), "nothing that small");
        assert_eq!(most(720, &[]), Some((1280, 720)));
    }
}

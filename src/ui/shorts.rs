//! Shorts: the upright, short videos. One at a time in a view of its own, gone through with the
//! wheel, two fingers or the arrows; and as cards, on their page, in searches and on channels.
//!
//! The list gone through is the one the first was picked from. At its end YouTube's own goes on.

use egui::{Align2, Color32, CornerRadius, Event, MouseWheelSource, MouseWheelUnit, Pos2, Rect, Response, Sense, TouchPhase, Ui, Vec2, pos2, vec2};

use super::controls::{self, Flash, Mark};
use super::videos::{self, Pick};
use super::widgets::{self, named};
use super::{Action, App, Page, comments, pointer_hide, shell, titlebar, watch, yours};
use crate::backend::Req;
use crate::browse::Channel;
use crate::model::Video;
use crate::theme::{self, icon};

/// How long going to another takes, seconds. One that isn't loaded yet is asked for a moment
/// after, so that hurrying past some doesn't ask for each.
const SLIDE: f64 = 0.22;
const SETTLE: f64 = 0.12;
/// How many after it are got ready. Each is one more YouTube is asked for.
const AFTER: usize = 1;
/// A stream asked for longer ago than this may have run out, seconds.
const FRESH: f64 = 900.0;
/// Started small, it's as sharp as it gets after this long, seconds.
const WHOLE_AT: f32 = 1.2;
/// The feed is asked for this long after the app opened, so it's there when it's wanted.
const EARLY: f64 = 4.0;
/// So near the end of the list, more of it is asked for.
const NEAR: usize = 3;
/// How far two fingers go for the next, points; how soon after one another notches of a wheel
/// count, and after what rest a new swipe begins, seconds.
const FAR: f32 = 36.0;
const NOTCH: f64 = 0.35;
const REST: f64 = 0.2;

/// Where cards leave the ids of those whose names aren't known.
const UNNAMED: &str = "shorts-unnamed";

/// A card's width at least, and the room between.
const CARD: f32 = 168.0;
const GAP: f32 = 14.0;
/// Beside the picture: the buttons' room, and the comments'.
const RAIL: f32 = 76.0;
/// From the button to the one before to the one to the next.
const ARROWS: f32 = 52.0;
const TALK: std::ops::RangeInclusive<f32> = 320.0..=420.0;

/// Up-and-down turns of the wheel and swipes, one Short each.
#[derive(Default)]
struct Steps {
    sum: f32,
    last: f64,
    /// This swipe has done its one.
    spent: bool,
    stepped: f64,
}

impl Steps {
    /// Takes them out of a frame's `events`: on (`true`) or back.
    fn take(&mut self, events: &mut Vec<Event>, time: f64) -> Option<bool> {
        let mut did = None;
        events.retain(|e| {
            let Event::MouseWheel { unit, delta, phase, modifiers, source } = e else { return true };
            if modifiers.any() {
                return true;
            }
            let gap = time - std::mem::replace(&mut self.last, time);
            if *unit != MouseWheelUnit::Point {
                if delta.y != 0.0 && time - self.stepped > NOTCH {
                    self.stepped = time;
                    did = Some(delta.y < 0.0);
                }
                return false;
            }
            if *source == MouseWheelSource::Momentum {
                return false;
            }
            if *phase == TouchPhase::Start || gap > REST {
                (self.sum, self.spent) = (0.0, false);
            }
            self.sum += delta.y;
            if !self.spent && self.sum.abs() >= FAR {
                (self.spent, self.stepped) = (true, time);
                did = Some(self.sum < 0.0);
            }
            false
        });
        did
    }
}

pub(super) struct Shorts {
    /// The video that plays is one.
    pub on: bool,
    /// They're shown at all; and the next comes by itself.
    pub show: bool,
    pub auto: bool,
    list: Vec<Video>,
    at: usize,
    /// Whose list it is, for the next of it.
    from: Page,
    /// Going to another: on or back, and since when.
    moved: Option<(bool, f64)>,
    /// When the one gone to is to be asked for.
    due: Option<f64>,
    steps: Steps,
    /// Streams got ready, and when; and those asked for.
    streams: Vec<(crate::yt::Stream, f64)>,
    asked: Vec<String>,
    /// It may be as sharp as it gets.
    pub whole: bool,
    /// When the app opened, until the feed has been asked for.
    opened: Option<f64>,
    /// Names asked for.
    names: std::collections::HashSet<String>,
    /// The comments are beside it, and where.
    talk: bool,
    talk_at: Option<Rect>,
    /// Its view was closed, which paused it; `hush`: it's still to be, as it was on its way.
    left: bool,
    hush: bool,
}

impl Shorts {
    pub fn new(show: bool, auto: bool) -> Self {
        Self { on: false, show, auto, list: Vec::new(), at: 0, from: Page::Shorts, moved: None, due: None, steps: Default::default(), streams: Vec::new(), asked: Vec::new(), whole: false, opened: Some(super::clock()), names: Default::default(), talk: false, talk_at: None, left: false, hush: false }
    }

    pub fn after(&self) -> Option<&Video> {
        self.list.get(self.at + 1)
    }

    pub fn has_before(&self) -> bool {
        self.at > 0
    }

    /// The pointer at `p` is over the comments, which scroll.
    pub fn reads(&self, p: Option<Pos2>) -> bool {
        p.zip(self.talk_at).is_some_and(|(p, r)| r.contains(p))
    }

    pub fn wheel(&mut self, events: &mut Vec<Event>, time: f64) -> Option<bool> {
        self.steps.take(events, time)
    }

    /// `id`'s stream, if it was got ready.
    pub fn stream(&self, id: &str) -> Option<crate::yt::Stream> {
        let now = super::clock();
        self.streams.iter().find(|(s, at)| s.video.id == id && now - at < FRESH).map(|(s, _)| s.clone())
    }

    /// Goes to `id`, in the list it's in now, or else in `other`, which it was picked from.
    fn go_to(&mut self, v: &Video, other: Option<(Page, Vec<Video>)>) {
        (self.on, self.due, self.left, self.hush, self.whole) = (true, None, false, false, false);
        if self.list.get(self.at).is_some_and(|l| l.id == v.id) {
            return;
        }
        self.moved = None;
        (self.from, self.list) = other.unwrap_or_else(|| (Page::Shorts, vec![v.clone()]));
        self.at = self.list.iter().position(|l| l.id == v.id).unwrap_or(0);
    }
}

impl App {
    /// `video` is about to play.
    pub(super) fn shorts_for(&mut self, video: &Video) {
        if !video.short {
            self.shorts.on = false;
            self.shorts.streams.clear();
            self.shorts.asked.clear();
            return;
        }
        let from = self.lists.iter().rev().find(|(_, l)| l.got.shorts.iter().any(|v| v.id == video.id));
        let from = from.map(|(p, l)| (p.clone(), l.got.shorts.clone()));
        self.shorts.go_to(video, from);
    }

    /// To the next Short (`true`), or the one before.
    pub(super) fn short_step(&mut self, on: bool) {
        let s = &mut self.shorts;
        let Some(to) = (if on { Some(s.at + 1) } else { s.at.checked_sub(1) }).filter(|to| *to < s.list.len()) else { return };
        s.at = to;
        if self.watching {
            let now = super::clock();
            s.moved = Some((on, now));
            s.due = Some(if self.player.is_aside(&s.list[to].id) { now } else { now + SETTLE });
            self.player.pause();
            self.flashed = None;
            self.seek_drag = None;
        } else {
            let v = s.list[to].clone();
            self.play_quietly(v);
        }
    }

    /// One has ended: the next one, or it once more. Whether either was so.
    pub(super) fn short_over(&mut self) -> bool {
        if self.sleep == Some(super::next::Sleep::End) || self.along.stay {
            return false;
        }
        if self.shorts.auto && !self.looping && self.shorts.after().is_some() {
            self.short_step(true);
        } else if self.length() > 0.0 {
            self.seek(0.0);
            self.player.play();
        }
        true
    }

    /// Once a frame, seen or not.
    pub(super) fn shorts_tick(&mut self, ctx: &egui::Context) {
        if self.shorts.opened.is_some_and(|at| super::clock() - at > EARLY) {
            self.shorts.opened = None;
            if self.shorts.show {
                self.list(&Page::Shorts);
            }
        }
        if !self.shorts.on {
            return;
        }
        let now = super::clock();
        if let Some(due) = self.shorts.due {
            if now >= due || !self.watching {
                let v = self.shorts.list[self.shorts.at].clone();
                self.play_quietly(v);
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(due - now));
            }
        }
        let seen = self.watching || self.corner_asked && !self.corner_shut || self.mini.busy() || self.mini.showing();
        let s = &mut self.shorts;
        if !seen && !s.left {
            (s.left, s.hush) = (true, true);
        } else if seen && s.left {
            (s.left, s.hush) = (false, false);
            self.set_playing(true);
        }
        if self.shorts.hush && self.asked.is_none() && self.found.is_none() {
            self.shorts.hush = false;
            self.player.pause();
        }
        self.more_shorts();
        if self.shorts.due.is_some() || self.asked.is_some() || !self.player.loaded() {
            return;
        }
        if !self.shorts.whole && self.playing() && self.shown_position() > WHOLE_AT {
            self.shorts.whole = true;
            self.limit_quality();
        }
        // The next ones all but surely come: they're to be there at once.
        if self.get_ready && self.player.picture().is_some() | !cfg!(target_os = "macos") {
            for v in self.shorts.list.iter().skip(self.shorts.at + 1).take(AFTER) {
                if !self.shorts.asked.contains(&v.id) {
                    self.shorts.asked.push(v.id.clone());
                    self.backend.request(Req::Ahead { id: v.id.clone(), sizes: false });
                }
            }
        }
    }

    /// A stream got ready: the next one's goes into a player, which loads its start.
    pub(super) fn on_ahead(&mut self, id: &str, found: Option<Box<crate::yt::Stream>>, list: Option<String>) {
        if let Some(list) = list {
            // A video that was pointed at, or the next one.
            self.at_hand = found.map(|s| (*s, list));
            return;
        }
        let s = &mut self.shorts;
        let Some(stream) = found.filter(|_| s.on) else {
            // One that can't be had stays asked for: this is come by at every frame, and would ask
            // without end. Gone to, it's asked for anyway.
            if !s.on {
                s.asked.retain(|a| a != id);
            }
            return;
        };
        s.streams.retain(|(o, _)| o.video.id != id);
        s.streams.push((*stream, super::clock()));
        if s.streams.len() > 8 {
            let gone = s.streams.remove(0);
            s.asked.retain(|a| *a != gone.0.video.id);
        }
    }

    /// Has the next Short loaded beside this one, and lets go of those no longer near.
    pub(super) fn load_next(&mut self, frame: &eframe::Frame) {
        // The video pointed at, once what plays has all it needs.
        if !self.shorts.on
            && crate::player::Player::has_room()
            && !self.buffering()
            && let Some((stream, list)) = self.at_hand.take()
            && self.current_id() != Some(stream.video.id.as_str())
        {
            self.player.get_ready(frame, &stream, Some(&list), &[&stream.video.id]);
        }
        // This one first.
        let shows = self.player.picture().is_some() || !cfg!(target_os = "macos");
        if !self.shorts.on || self.shorts.due.is_some() || !shows || !crate::player::Player::has_room() {
            return;
        }
        let Some(next) = self.shorts.after().map(|v| v.id.clone()).filter(|id| !self.player.is_aside(id)) else { return };
        let Some(stream) = self.shorts.stream(&next) else { return };
        let before = self.shorts.at.checked_sub(1).map(|i| self.shorts.list[i].id.clone()).unwrap_or_default();
        self.player.get_ready(frame, &stream, None, &[&next, &before]);
    }

    /// What Shorts are called, wherever they're listed.
    pub(super) fn on_names(&mut self, found: Vec<(String, String, String)>) {
        let lists = self.lists.iter_mut().flat_map(|(_, l)| l.got.shorts.iter_mut());
        for v in lists.chain(self.shorts.list.iter_mut()).filter(|v| v.title.is_empty()) {
            if let Some((_, title, whose)) = found.iter().find(|n| n.0 == v.id) {
                v.title.clone_from(title);
                v.channel.clone_from(whose);
            }
        }
    }

    /// Near the end of the list, more of it, or else YouTube's.
    fn more_shorts(&mut self) {
        if self.shorts.at + NEAR < self.shorts.list.len() {
            return;
        }
        let from = self.shorts.from.clone();
        let mut l = std::mem::take(&mut self.shorts.list);
        let had = self.list(&from);
        let (more, waits, failed) = (had.got.more.is_some(), had.waits(), had.error.is_some());
        for v in &had.got.shorts {
            if !l.iter().any(|o| o.id == v.id) {
                l.push(v.clone());
            }
        }
        self.shorts.list = l;
        if self.shorts.at + NEAR < self.shorts.list.len() || waits {
            return;
        }
        if more && !failed {
            self.ask_list(&from);
        } else if from != Page::Shorts {
            self.shorts.from = Page::Shorts;
        }
    }
}

/// The largest 9:16 rect in `room`, in its middle.
pub(super) fn upright(room: Rect) -> Rect {
    let h = room.height().min(room.width() * 16.0 / 9.0).max(0.0);
    Rect::from_center_size(room.center(), vec2(h * 9.0 / 16.0, h))
}

/// The Short `id`'s picture.
pub(super) fn cover(ui: &Ui, r: Rect, id: &str, radius: f32) {
    ui.painter().rect_filled(r, radius, Color32::from_gray(24));
    widgets::paint_cover(ui, &crate::browse::tall(id), r, radius);
}

/// Where things go in the view.
struct Places {
    picture: Rect,
    rail: Pos2,
    talk: Option<Rect>,
}

fn places(body: Rect, talk: bool) -> Places {
    let panel = (body.width() * 0.34).clamp(*TALK.start(), *TALK.end()).min(body.width());
    let least = 180.0 + 2.0 * RAIL;
    // With no room for both the comments go over the picture.
    let beside = talk && body.width() >= least + panel;
    let room = if beside { body.with_max_x(body.right() - panel) } else { body };
    let picture = upright(room.shrink2(vec2(RAIL.min((room.width() - 120.0).max(0.0) / 2.0), 0.0)));
    Places {
        picture,
        rail: pos2(picture.right() + RAIL / 2.0, picture.bottom()),
        talk: talk.then(|| body.with_min_x(body.right() - panel)),
    }
}

/// The view, on `sheet`, `np` of the way up.
pub(super) fn view(app: &mut App, ui: &mut Ui, sheet: Rect, np: f32, now: f64) {
    let top = if app.fullscreen { 14.0 } else { titlebar::HEIGHT };
    let body = Rect::from_min_max(pos2(sheet.left() + 20.0, sheet.top() + top), pos2(sheet.right() - 20.0, sheet.bottom() - 16.0));
    let at = places(body, app.shorts.talk);
    let radius = theme::thumb_radius() * 1.8;
    if !app.fullscreen {
        watch::header(app, ui, sheet);
    }
    app.gestures.stage = Some(at.picture);
    app.shorts.talk_at = at.talk;
    let Some(v) = app.shorts.list.get(app.shorts.at).cloned() else { return };
    // The cover of the next, for when it's gone to.
    if let Some(next) = app.shorts.after() {
        let _ = egui::Image::new(crate::browse::tall(&next.id)).load_for_size(ui.ctx(), at.picture.size());
    }

    let mut p = 1.0;
    if let Some((on, since)) = app.shorts.moved {
        let t = if theme::anim_off() { 1.0 } else { (super::clock() - since) / theme::secs(SLIDE) };
        if t >= 1.0 {
            app.shorts.moved = None;
            app.player.show_aside(None);
        } else {
            p = theme::ease_out(t as f32);
            let far = vec2(0.0, (sheet.height() + 20.0) * if on { 1.0 } else { -1.0 });
            // The one that leaves is still the player's.
            let leaving = at.picture.translate(-far * p);
            let was = if on { app.shorts.at.checked_sub(1) } else { Some(app.shorts.at + 1) };
            if let Some(old) = was.and_then(|i| app.shorts.list.get(i)).map(|v| v.id.clone()) {
                if app.current_id() == Some(old.as_str()) && watch::under() {
                    watch::picture(app, ui, leaving, radius, true, now);
                } else if app.player.is_aside(&old) && watch::under() {
                    let zoom = f64::from(ui.ctx().zoom_factor());
                    app.player.show_aside(Some((&old, [leaving.left(), leaving.top(), leaving.width(), leaving.height()].map(|v| f64::from(v) * zoom))));
                    crate::shader::cut(ui.painter(), leaving, radius);
                } else {
                    cover(ui, leaving, &old, radius);
                }
            }
            let coming = at.picture.translate(far * (1.0 - p));
            if app.current_id() == Some(v.id.as_str()) && watch::under() && app.player.picture().is_some() {
                watch::picture(app, ui, coming, radius, true, now);
            } else {
                cover(ui, coming, &v.id, radius);
            }
            app.sliding = true;
            ui.ctx().request_repaint();
        }
    }
    let here = app.current_id() == Some(v.id.as_str());
    if p >= 1.0 {
        if here {
            stage(app, ui, at.picture, radius, np >= 1.0, now);
        } else {
            // Asked for in a moment.
            app.player.show_at(None);
            cover(ui, at.picture, &v.id, radius);
        }
    }
    let v = if here { app.current().cloned().unwrap_or(v) } else { v };
    if p >= 1.0 {
        about(app, ui, at.picture, radius, &v, here);
    }
    rail(app, ui, at.rail, at.picture.height(), &v, here);
    // Over the others, and there with the comments open too.
    for on in [false, true] {
        let there = if on { app.shorts.after().is_some() } else { app.shorts.has_before() };
        let (glyph, tip, key) = if on { (icon::CHEVRON_DOWN, crate::tr!("shorts-next"), "↓") } else { (icon::CHEVRON_UP, crate::tr!("shorts-previous"), "↑") };
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("short-to", on)).max_rect(body));
        if !there {
            child.multiply_opacity(0.35);
        }
        let tip = crate::tr!("player-with-shortcut", action = tip, key = key);
        if round(&mut child, pos2(at.rail.x, at.picture.top() + if on { 24.0 + ARROWS } else { 24.0 }), glyph, "", &tip, false).clicked() {
            app.short_step(on);
        }
    }
    if let Some(r) = at.talk {
        talk(app, ui, r, &v, here);
    }
}

/// The picture and what's on it while it plays: a click plays or pauses, two go full screen.
fn stage(app: &mut App, ui: &mut Ui, at: Rect, radius: f32, still: bool, now: f64) {
    let resp = ui.interact(at, ui.scope_id().with("short"), Sense::click());
    let ctx = ui.ctx().clone();
    let (open, id) = (egui::Popup::is_any_open(&ctx), ui.scope_id().with("short-menu-was"));
    let menu = ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or_default::<bool>(id), open));
    let held = app.hold_for_speed(ui, &resp);
    widgets::right_click_menu(&resp).show(|ui| controls::video_menu(app, ui));
    if resp.double_clicked() {
        app.toggle();
        app.flashed = None;
        app.set_fullscreen(&ctx, !app.fullscreen);
    } else if resp.clicked() && !held && !menu && app.video_error.is_none() {
        app.flash(if app.playing() || app.buffering() { Flash::Pause } else { Flash::Play });
        app.toggle();
    }
    watch::picture(app, ui, at, radius, still, now);
    if app.video_error.is_some() {
        return;
    }
    controls::captions(app, ui, at, 120.0);
    controls::flashed(app, ui, at);
    if app.gestures.held.is_some() {
        controls::label(ui, at, &controls::speed_name(super::gestures::HELD_SPEED), 1.0);
    }

    // Its buttons, along the top.
    let over = ctx.pointer_hover_pos().is_some_and(|p| at.contains(p));
    let idle = app.player.loaded() && !app.playing() && !app.buffering();
    let shown = idle || open || over && pointer_hide::awake(&ctx, false, now);
    let t = theme::anim_bool(&ctx, "short-over", shown, 0.18);
    if t <= 0.0 {
        return;
    }
    let mut ui = ui.new_child(egui::UiBuilder::new().id_salt("short-over").max_rect(at));
    ui.multiply_opacity(t);
    let ui = &mut ui;
    // From a strip with the picture's own corners.
    let (r, dark) = (radius as u8, Color32::from_black_alpha(130));
    let strip = at.with_max_y(at.top() + radius);
    ui.painter().rect_filled(strip, CornerRadius { nw: r, ne: r, sw: 0, se: 0 }, dark);
    shell::smooth_vgradient(ui.painter(), Rect::from_min_max(strip.left_bottom(), pos2(at.right(), at.top() + 84.0)), dark, Color32::TRANSPARENT);
    let y = at.top() + 28.0;
    let playing = app.playing() || app.buffering();
    let (glyph, tip) = if playing { (icon::PAUSE, crate::tr!("ui-pause")) } else { (icon::PLAY, crate::tr!("ui-play")) };
    if controls::button(ui, pos2(at.left() + 28.0, y), 1.0, "short-play", tip, Mark::Glyph(glyph), false).clicked() {
        app.toggle();
    }
    controls::volume(app, ui, pos2(at.left() + 68.0, y), 40.0, 1.0);
    let (glyph, tip) = if app.fullscreen { (icon::SHRINK, crate::tr!("player-exit-full-screen")) } else { (icon::EXPAND, crate::tr!("player-full-screen")) };
    if controls::button(ui, pos2(at.right() - 28.0, y), 1.0, "short-full", tip, Mark::Glyph(glyph), false).clicked() {
        app.set_fullscreen(&ctx, !app.fullscreen);
    }
    let gear = controls::button(ui, pos2(at.right() - 68.0, y), 1.0, "short-gear", crate::tr!("settings-title"), Mark::Glyph(icon::SETTINGS), false);
    controls::settings(app, ui, &gear, at);
}

/// Whose it is, its title, and how far it is, at the picture's foot.
fn about(app: &mut App, ui: &mut Ui, at: Rect, radius: f32, v: &Video, here: bool) {
    if here && app.video_error.is_some() {
        return;
    }
    let (r, dark) = (radius as u8, Color32::from_black_alpha(190));
    let strip = at.with_min_y(at.bottom() - radius);
    shell::smooth_vgradient(ui.painter(), Rect::from_min_max(pos2(at.left(), at.bottom() - 190.0), strip.right_top()), Color32::TRANSPARENT, dark);
    ui.painter().rect_filled(strip, CornerRadius { nw: 0, ne: 0, sw: r, se: r }, dark);

    let inner = at.shrink2(vec2(16.0, 0.0));
    let title = widgets::galley_wrapped_based(ui, &v.title, theme::regular(14.5), Color32::WHITE, inner.width(), 2, None);
    let y = at.bottom() - 24.0 - title.size().y;
    ui.painter().galley(pos2(inner.left(), y), title, Color32::WHITE);

    let known = match &app.details {
        Some(Ok(d)) if here => Some(d.channel.clone()).filter(|c| !c.id.is_empty()),
        _ => None,
    };
    let whose = known.or_else(|| Some(Channel { id: v.channel_id.clone()?, name: v.channel.clone(), ..Default::default() }));
    if let Some(c) = whose {
        let cy = y - 28.0;
        let pic = Rect::from_center_size(pos2(inner.left() + 17.0, cy), Vec2::splat(34.0));
        videos::avatar(ui, pic, c.avatar.as_deref());
        let button = yours::follow_chip(app, ui, pos2(inner.right(), cy), &c, at.width() < 300.0);
        let name = if v.channel.is_empty() { &c.name } else { &v.channel };
        let w = (inner.right() - button - pic.right() - 20.0).max(20.0);
        let text = widgets::text_at(ui, pos2(pic.right() + 10.0, cy - 9.0), name, theme::semibold(14.5), Color32::WHITE, w);
        let resp = named(ui.interact(pic.union(text), ui.scope_id().with("short-whose"), Sense::click()), name).on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.clicked() {
            app.actions.push(Action::Go(Page::Channel(c.id)));
        }
    }

    let total = app.length();
    if !here || total <= 0.0 {
        return;
    }
    // Clear of the round corners.
    let line = Rect::from_min_max(pos2(at.left() + radius, at.bottom() - 11.0), pos2(at.right() - radius, at.bottom() - 8.0));
    let resp = ui.interact(line.expand2(vec2(4.0, 8.0)), ui.scope_id().with("short-seek"), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.widget_info(|| egui::WidgetInfo::slider(true, app.shown_position().into(), crate::tr!("ui-seek")));
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered() || resp.dragged(), 0.12);
    if let Some(p) = resp.interact_pointer_pos() {
        let to = egui::remap_clamp(p.x, line.x_range(), 0.0..=total);
        if resp.dragged() {
            app.seek_drag = Some(to);
        }
        if resp.drag_stopped() || resp.clicked() {
            app.seek_drag = None;
            app.actions.push(Action::Seek(to));
        }
    }
    let line = line.expand2(vec2(0.0, h));
    let x = line.left() + line.width() * (app.shown_position() / total).clamp(0.0, 1.0);
    ui.painter().rect_filled(line, 2.0, Color32::from_white_alpha(80));
    ui.painter().rect_filled(line.with_max_x(x), 2.0, app.accent_color());
    if h > 0.0 {
        ui.painter().circle_filled(pos2(x, line.center().y), 6.0 * h, app.accent_color());
    }
}

/// A round button at `c`, `label` under it. `name`: what it does.
fn round(ui: &mut Ui, c: Pos2, glyph: char, label: &str, name: &str, on: bool) -> Response {
    let r = Rect::from_center_size(c, Vec2::splat(46.0));
    let resp = named(ui.interact(r, ui.scope_id().with(("round", glyph)), Sense::click()), name).on_hover_cursor(egui::CursorIcon::PointingHand);
    let resp = if egui::Popup::is_any_open(ui.ctx()) { resp } else { resp.on_hover_text(name) };
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
    ui.painter().circle_filled(c, 23.0, theme::glass(0.12 + 0.08 * h));
    let accent = ui.ctx().data(|d| d.get_temp::<Color32>(egui::Id::unique("accent"))).unwrap_or(theme::RED);
    widgets::icon_at(ui, c, glyph, 21.0, if on { accent } else { theme::text() });
    widgets::focus_ring(ui, &resp, r, 23.0);
    if !label.is_empty() {
        ui.painter().text(c + vec2(0.0, 26.0), Align2::CENTER_TOP, label, theme::semibold(12.0), theme::text());
    }
    resp
}

/// Beside the picture, up from `foot`: like, comments, save, share and more.
fn rail(app: &mut App, ui: &mut Ui, foot: Pos2, room: f32, v: &Video, here: bool) {
    let step = ((room - ARROWS - 46.0 - 24.0) / 5.0).clamp(46.0, 70.0);
    // Closer together there's no room for what's under them.
    let label = |s: &str| if step < 60.0 { String::new() } else { s.to_owned() };
    let (likes, talk) = match &app.details {
        Some(Ok(d)) if here => (d.likes.clone(), if app.talk.count().is_empty() { d.comments.count.clone() } else { app.talk.count().to_owned() }),
        _ => Default::default(),
    };
    let mut c = foot - vec2(0.0, 24.0);
    let more = round(ui, c, icon::MORE, "", crate::tr!("more"), false);
    if here {
        widgets::menu_popup(&more).show(|ui| controls::video_menu(app, ui));
    }
    c.y -= step.min(58.0);
    if round(ui, c, icon::SHARE, "", crate::tr!("ui-copy-link"), false).clicked() {
        ui.ctx().copy_text(format!("https://www.youtube.com/shorts/{}", v.id));
        app.toast(crate::tr!("link-copied"));
    }
    c.y -= step.min(58.0);
    if round(ui, c, icon::LIST_PLUS, "", crate::tr!("save-to"), false).clicked() {
        app.dialog = Some(super::dialogs::Dialog::Save(v.clone(), String::new()));
    }
    c.y -= step;
    if round(ui, c, icon::COMMENT, &label(&talk), crate::tr!("comments"), app.shorts.talk).clicked() {
        app.shorts.talk = !app.shorts.talk;
    }
    c.y -= step;
    let on = app.library.likes(&v.id);
    if round(ui, c, icon::THUMBS_UP, &label(&likes), if on { crate::tr!("like-undo") } else { crate::tr!("like") }, on).clicked() {
        app.toggle_like(v);
    }
}

/// Its title, views and comments, in `r`.
fn talk(app: &mut App, ui: &mut Ui, r: Rect, v: &Video, here: bool) {
    // Nothing under it plays or pauses.
    ui.interact(r, ui.scope_id().with("short-talk"), Sense::click());
    ui.painter().rect_filled(r, theme::corner(16.0), app.look().solid());
    ui.painter().rect_filled(r, theme::corner(16.0), theme::glass(0.06));
    let x = pos2(r.right() - 26.0, r.top() + 26.0);
    let hit = Rect::from_center_size(x, Vec2::splat(32.0));
    let shut = named(ui.interact(hit, ui.scope_id().with("short-talk-shut"), Sense::click()), crate::tr!("ui-close")).on_hover_cursor(egui::CursorIcon::PointingHand);
    widgets::icon_at(ui, x, icon::X, 18.0, if shut.hovered() { theme::text() } else { theme::text_dim() });
    if shut.clicked() {
        app.shorts.talk = false;
    }
    let inner = Rect::from_min_max(r.min + vec2(18.0, 14.0), r.max - vec2(8.0, 12.0));
    let w = inner.width() - 44.0;
    let title = widgets::galley_wrapped_based(ui, &v.title, theme::semibold(15.0), theme::text(), w, 4, None);
    let mut y = inner.top() + title.size().y + 4.0;
    ui.painter().galley(inner.min, title, theme::text());
    if !here {
        return;
    }
    let said = match &app.details {
        Some(Ok(d)) => [d.views.as_str(), d.date.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "),
        _ => String::new(),
    };
    if !said.is_empty() {
        widgets::text_at(ui, pos2(inner.left(), y), &said, theme::regular(13.0), theme::text_dim(), w);
        y += 20.0;
    }
    y += 10.0;
    let failed = match &app.details {
        Some(Err(why)) => Some(why.clone()),
        _ => None,
    };
    let list = inner.with_min_y(y);
    let (pick, _) = ui.push_id(&v.id, |ui| watch::scrolled(ui, list, "short-comments", |ui| {
        if let Some(why) = failed {
            ui.label(egui::RichText::new(why).font(theme::regular(13.5)).color(theme::text_dim()));
            ui.add_space(8.0);
            if widgets::pill(ui, crate::tr!("ui-try-again"), None, false).clicked() {
                app.ask_details(&v.id);
            }
            return None;
        }
        if app.details.is_none() {
            ui.vertical_centered(widgets::loader);
            return None;
        }
        comments::section(app, ui, false)
    })).inner;
    if let Some(p) = pick {
        p.run(app);
    }
}

// ------------------------------------------------------------------ cards

fn columns(room: f32) -> usize {
    ((room + GAP) / (CARD + GAP)).floor().max(2.0) as usize
}

/// Their page: YouTube's own, one after another.
pub(super) fn page(app: &mut App, ui: &mut Ui) {
    let right = yours::title_row(ui, crate::tr!("shorts"));
    if yours::again_button(ui, right, false) {
        app.drop_list(&Page::Shorts);
    }
    ui.add_space(18.0);
    app.list(&Page::Shorts);
    let Some((_, l)) = app.lists.last() else { return };
    let pick = grid(ui, &l.got.shorts, "shorts");
    let unnamed: Vec<String> = ui.data_mut(|d| d.remove_temp(egui::Id::unique(UNNAMED))).unwrap_or_default();
    let ids: Vec<String> = unnamed.into_iter().filter(|id| app.shorts.names.insert(id.clone())).collect();
    if !ids.is_empty() {
        app.backend.request(Req::Names { ids });
    }
    videos::foot(app, ui, &Page::Shorts);
    if let Some(p) = pick {
        p.run(app);
    }
}

/// One row of `all`, under their name.
pub(super) fn row(ui: &mut Ui, all: &[Video], key: &str) -> Option<Pick> {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    widgets::icon_at(ui, pos2(r.left() + 10.0, r.top() + 13.0), icon::SHORTS, 20.0, theme::text());
    widgets::text_at(ui, pos2(r.left() + 28.0, r.top()), crate::tr!("shorts"), theme::bold(20.0), theme::text(), r.width());
    ui.add_space(12.0);
    let n = columns(ui.available_width()).min(all.len());
    grid(ui, &all[..n], &format!("{key}-shorts"))
}

pub(super) fn grid(ui: &mut Ui, all: &[Video], key: &str) -> Option<Pick> {
    let columns = columns(ui.available_width());
    let w = (ui.available_width() - GAP * (columns as f32 - 1.0)) / columns as f32;
    let mut pick = None;
    ui.push_id(key, |ui| {
        ui.spacing_mut().item_spacing = vec2(GAP, GAP);
        for some in all.chunks(columns) {
            ui.horizontal(|ui| {
                for v in some {
                    pick = ui.push_id(&v.id, |ui| card(ui, v, w)).inner.or(pick.take());
                }
            });
        }
    });
    pick
}

/// A Short `w` wide: its picture, with its title and views on it where they're known.
fn card(ui: &mut Ui, v: &Video, w: f32) -> Option<Pick> {
    let (r, resp) = ui.allocate_exact_size(vec2(w, w * 16.0 / 9.0), Sense::click());
    let resp = named(resp, if v.title.is_empty() { crate::tr!("shorts") } else { &v.title }).on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(r) {
        return None;
    }
    let radius = theme::thumb_radius() * 1.5;
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
    ui.painter().rect_filled(r, radius, theme::glass_panel(0.07));
    widgets::paint_cover(ui, &crate::browse::tall(&v.id), r, radius);
    if h > 0.0 {
        ui.painter().rect_filled(r, radius, theme::shade(0.25 * h));
        widgets::play_triangle(ui, r.center(), 15.0, theme::with_alpha(Color32::WHITE, h));
    }
    if v.title.is_empty() {
        // In sight with no name: it's asked for.
        ui.data_mut(|d| d.get_temp_mut_or_default::<Vec<String>>(egui::Id::unique(UNNAMED)).push(v.id.clone()));
    } else {
        let (c, dark) = (radius as u8, Color32::from_black_alpha(200));
        let strip = r.with_min_y(r.bottom() - radius);
        shell::smooth_vgradient(ui.painter(), Rect::from_min_max(pos2(r.left(), r.bottom() - 120.0), strip.right_top()), Color32::TRANSPARENT, dark);
        ui.painter().rect_filled(strip, CornerRadius { nw: 0, ne: 0, sw: c, se: c }, dark);
        let title = widgets::galley_wrapped_based(ui, &v.title, theme::semibold(13.5), Color32::WHITE, w - 24.0, 2, None);
        let mut y = r.bottom() - 12.0;
        let under = if v.info.is_empty() { &v.channel } else { &v.info };
        if !under.is_empty() {
            y -= 17.0;
            widgets::text_at(ui, pos2(r.left() + 12.0, y), under, theme::regular(12.5), Color32::from_white_alpha(210), w - 24.0);
        }
        ui.painter().galley(pos2(r.left() + 12.0, y - title.size().y - 2.0), title, Color32::WHITE);
    }
    widgets::focus_ring(ui, &resp, r, radius);
    let mut pick = videos::clicked(ui, &resp, v);
    videos::menu(&resp, v, None, &mut pick);
    pick
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Modifiers;

    fn wheel(unit: MouseWheelUnit, y: f32, phase: TouchPhase, source: MouseWheelSource) -> Event {
        Event::MouseWheel { unit, delta: vec2(0.0, y), phase, modifiers: Modifiers::NONE, source }
    }

    fn short(id: &str) -> Video {
        Video { id: id.into(), short: true, ..Default::default() }
    }

    #[test]
    fn a_swipe_goes_one_on_however_long_it_is_and_coasts() {
        let mut s = Steps::default();
        let mut time = 10.0;
        let mut go = |phase, y, source, wait: f64| {
            time += wait;
            s.take(&mut vec![wheel(MouseWheelUnit::Point, y, phase, source)], time)
        };
        use MouseWheelSource::{Momentum, Trackpad};
        assert_eq!(go(TouchPhase::Start, -10.0, Trackpad, 0.0), None);
        assert_eq!(go(TouchPhase::Move, -30.0, Trackpad, 0.016), Some(true));
        for _ in 0..20 {
            assert_eq!(go(TouchPhase::Move, -30.0, Trackpad, 0.016), None);
            assert_eq!(go(TouchPhase::Move, -30.0, Momentum, 0.016), None);
        }
        assert_eq!(go(TouchPhase::Start, 60.0, Trackpad, 0.016), Some(false), "the next swipe, back");
    }

    #[test]
    fn a_wheels_notches_count_but_not_too_fast() {
        let mut s = Steps::default();
        let mut at = |time| s.take(&mut vec![wheel(MouseWheelUnit::Line, -1.0, TouchPhase::Move, MouseWheelSource::Wheel)], time);
        assert_eq!((at(5.0), at(5.1), at(5.5)), (Some(true), None, Some(true)));
    }

    #[test]
    fn one_picked_from_a_list_goes_on_in_it() {
        let mut s = Shorts::new(true, false);
        let list = || Some((Page::Channel("c".into()), vec![short("a"), short("b"), short("c")]));
        s.go_to(&short("b"), list());
        assert!(s.on && s.has_before() && s.after().is_some_and(|v| v.id == "c"));
        // Gone to within it, it stays the list; what's added isn't there twice.
        s.at = 2;
        s.go_to(&short("c"), None);
        assert_eq!((s.list.len(), s.at, &s.from), (3, 2, &Page::Channel("c".into())));
        // From a link: alone, and YouTube's go on after it.
        s.go_to(&short("z"), None);
        assert_eq!((s.list.len(), s.at, &s.from, s.has_before()), (1, 0, &Page::Shorts, false));
    }

    #[test]
    fn everything_fits_beside_the_picture() {
        for (w, h) in [(420.0, 500.0), (760.0, 480.0), (1200.0, 760.0), (2400.0, 1300.0)] {
            let body = Rect::from_min_size(pos2(20.0, 50.0), vec2(w, h));
            for talk in [false, true] {
                let p = places(body, talk);
                assert!((p.picture.height() / p.picture.width() - 16.0 / 9.0).abs() < 0.01);
                assert!(body.expand(0.5).contains_rect(p.picture) && p.rail.x + 23.0 <= body.right(), "{w}x{h} {talk}");
                if let Some(t) = p.talk.filter(|_| w > 800.0) {
                    assert!(t.left() >= p.rail.x + 23.0, "{w}x{h}");
                }
            }
        }
    }
}

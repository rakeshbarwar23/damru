//! What's drawn on the picture itself: the seek bar with its chapters and small pictures, the
//! buttons, the settings menu, subtitles, and what a key just did. Also the video in the
//! corner, which plays on over the pages once its view is closed.

use egui::{Align2, Color32, CornerRadius, Rect, Response, Sense, Ui, Vec2, pos2, vec2};

use super::widgets::{self, icon_at, named};
use super::{Action, App, bar, next, pages, pointer_hide, shell, watch};
use crate::theme::{self, icon};

/// Lucide 0.460's outlines (ISC, as the icon font).
const WIDER: &str = "M4 6h16a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2z";
const AGAIN: &str = "M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8M3 3v5h5";

/// Narrower than this the picture has only the buttons it can't do without.
const ROOMY: f32 = 620.0;
pub(super) const SPEEDS: [f32; 11] = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0, 4.0];
/// The least and the most it goes, by [`FINE`] at a time.
const SPEED_RANGE: (f32, f32) = (0.2, 4.0);
const FINE: f32 = 0.1;
/// How long until it stops by itself, minutes; and how large subtitles are, by name.
const SLEEPS: [u32; 6] = [10, 15, 20, 30, 45, 60];
pub(super) const CAPTION_SIZES: [f32; 4] = [0.75, 1.0, 1.3, 1.7];

/// How dark the controls' shade is at the picture's foot, of 255: less on the wide one, which
/// runs into the page.
const DARK: u8 = 200;
pub(super) const SHADE: u8 = 130;
/// SponsorBlock's green.
const MARKED: Color32 = Color32::from_rgb(0, 212, 0);

/// What a click or a key just did, shown on the picture for a moment.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Flash {
    Play,
    Pause,
    Back,
    On,
    Volume,
    Speed,
}
const FLASH_SECS: f64 = 0.7;

#[derive(Clone, Copy)]
pub(super) enum Mark {
    Glyph(char),
    Path(&'static str),
}

fn white(a: f32) -> Color32 {
    Color32::from_white_alpha((a * 255.0) as u8)
}

pub(super) fn speed_name(s: f32) -> String {
    // Two places at most: 1.1 + 0.1 isn't quite 1.2.
    format!("{}×", (s * 100.0).round() / 100.0)
}

impl App {
    pub(super) fn flash(&mut self, what: Flash) {
        self.flashed = Some((what, super::clock()));
    }

    /// The next speed up or down.
    pub(super) fn step_speed(&mut self, up: bool) {
        let now = self.player.speed();
        let to = if up { SPEEDS.into_iter().find(|s| *s > now + 0.01) } else { SPEEDS.into_iter().rev().find(|s| *s < now - 0.01) };
        self.player.set_speed(to.unwrap_or(now));
        self.flash(Flash::Speed);
    }

    /// A tenth faster or slower.
    pub(super) fn nudge_speed(&mut self, up: bool) {
        self.player.set_speed(nudged(self.player.speed(), up));
        self.flash(Flash::Speed);
    }

    pub(super) fn set_fill(&mut self, on: bool) {
        self.fill = on;
        self.player.set_fill(on);
        self.toast(if on { crate::tr!("fill-on") } else { crate::tr!("fill-off") });
    }

    pub(super) fn toggle_loop(&mut self) {
        self.looping = !self.looping;
        self.toast(if self.looping { crate::tr!("loop-on") } else { crate::tr!("loop-off") });
    }

    /// The chapter at `at`, and where it is.
    fn chapter_at(&self, at: f32) -> Option<&str> {
        let Some(Ok(d)) = &self.details else { return None };
        d.chapters.iter().rev().find(|(start, _)| *start <= at + 0.05).map(|(_, name)| name.as_str())
    }
}

/// `now` a tenth up or down, on whole tenths.
fn nudged(now: f32, up: bool) -> f32 {
    let tenths = (now / FINE + if up { 0.01 } else { -0.01 }).round() + 0.0;
    let on = (tenths * FINE - now).abs() < 0.001;
    let to = if on { tenths + if up { 1.0 } else { -1.0 } } else if up { (now / FINE).ceil() } else { (now / FINE).floor() };
    ((to * FINE * 100.0).round() / 100.0).clamp(SPEED_RANGE.0, SPEED_RANGE.1)
}

/// What a picture this many lines high is known as.
fn badge(lines: u32) -> &'static str {
    match lines {
        4320.. => "8K",
        2160.. => "4K",
        1080.. => "HD",
        _ => "",
    }
}

/// The video's bar cut at its chapters: from where to where, seconds.
fn stretches(starts: impl Iterator<Item = f32>, total: f32) -> Vec<(f32, f32)> {
    let mut cuts: Vec<f32> = starts.filter(|s| *s > 0.0 && *s < total).collect();
    cuts.push(total);
    let mut from = 0.0;
    cuts.into_iter().map(|to| (std::mem::replace(&mut from, to), to)).collect()
}

/// Everything over the picture at `picture`, whose corners are `radius` round: how much of it
/// shows.
pub(super) fn over(app: &mut App, ui: &mut Ui, picture: Rect, radius: f32, now: f64) -> f32 {
    // With the video's view over everything they'd be out of sight, and still take clicks.
    if app.video_error.is_some() || (cfg!(target_os = "macos") && !crate::shader::can_cut() && app.player.picture().is_some()) {
        return 1.0;
    }
    let ctx = ui.ctx().clone();
    let k = if app.fullscreen { 1.2 } else { 1.0 };
    let row_h = 46.0 * k;
    let foot = picture.with_min_y(picture.bottom() - row_h - 24.0);
    let pointer = ctx.pointer_hover_pos().filter(|p| picture.contains(*p));
    let held = pointer.is_some_and(|p| foot.contains(p));
    let gear_open = egui::Popup::is_any_open(&ctx);
    let idle = app.player.loaded() && !app.playing() && !app.buffering();
    // Asked first: it counts from the pointer's last move.
    let awake = pointer_hide::awake(&ctx, held, now);
    let shown = idle || app.drawer.up() || app.seek_drag.is_some() || gear_open || (pointer.is_some() && awake);
    if held {
        pointer_hide::keep(&ctx);
    }
    let t = theme::anim_bool(&ctx, "over-controls", shown, 0.18);

    captions(app, ui, picture, (row_h + 22.0) * t);
    flashed(app, ui, picture);
    let ending = app.along.ended.is_some() && app.goes_on();
    if ending {
        up_next(app, ui, picture, radius);
    } else if app.along.ended.is_some() && !app.looping && again(ui, picture).clicked() {
        app.toggle();
    }
    if t <= 0.0 {
        return 0.0;
    }

    let mut ui = ui.new_child(egui::UiBuilder::new().id_salt("over").max_rect(picture));
    ui.set_clip_rect(picture.expand(1.0));
    ui.multiply_opacity(t);
    let ui = &mut ui;
    // The shade ends in a strip with the picture's own corners.
    let dark = Color32::from_black_alpha(if app.wider && !app.fullscreen { SHADE } else { DARK });
    let strip = picture.with_min_y(picture.bottom() - radius.max(1.0));
    shell::smooth_vgradient(ui.painter(), Rect::from_min_max(pos2(picture.left(), picture.bottom() - row_h - 96.0), strip.right_top()), Color32::TRANSPARENT, dark);
    let r = radius as u8;
    ui.painter().rect_filled(strip, CornerRadius { nw: 0, ne: 0, sw: r, se: r }, dark);
    // Nothing under the buttons plays or pauses.
    ui.interact(foot, ui.scope_id().with("foot"), Sense::click());

    let inner = picture.shrink2(vec2(14.0 * k, 0.0));
    let line_y = picture.bottom() - row_h - 6.0;
    seek(app, ui, inner, line_y, picture, k);

    let cy = picture.bottom() - row_h / 2.0 - 1.0;
    let roomy = picture.width() >= ROOMY;
    let step = 40.0 * k;
    // From the left.
    let mut x = inner.left() + step / 2.0 - 6.0;
    let playing = app.playing() || app.buffering();
    let resp = blank(ui, pos2(x, cy), step, "play", if playing { crate::tr!("ui-pause") } else { crate::tr!("ui-play") });
    if app.along.ended.is_some() {
        super::vector::lucide(ui, AGAIN, resp.rect.center(), 20.0 * k, Color32::WHITE);
    } else if playing {
        widgets::pause_bars(ui, resp.rect.center(), 9.0 * k, Color32::WHITE);
    } else {
        widgets::play_triangle(ui, resp.rect.center(), 9.5 * k, Color32::WHITE);
    }
    if resp.clicked() {
        app.toggle();
    }
    x += step;
    if roomy || app.fullscreen {
        for back in [true, false] {
            let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("skip", back)).max_rect(Rect::from_center_size(pos2(x, cy), Vec2::splat(20.0 * k + 16.0))));
            if widgets::skip_button(&mut child, back, 20.0 * k).clicked() {
                app.skip(back);
            }
            x += step;
        }
    }
    if let Some(name) = app.upcoming().map(|v| crate::tr!("video-next", title = v.title.as_str()))
        && button(ui, pos2(x, cy), k, "next", &name, Mark::Glyph(icon::SKIP_FORWARD), false).clicked()
    {
        app.play_next();
    }
    x += if app.upcoming().is_some() { step } else { 0.0 };
    x = volume(app, ui, pos2(x, cy), step, k);
    let total = app.length();
    let live = app.video.as_ref().is_some_and(|v| v.live);
    let font = theme::semibold(13.0 * k);
    if live || total <= 0.0 {
        if live {
            ui.painter().circle_filled(pos2(x + 8.0, cy), 4.0 * k, theme::RED);
            x = ui.painter().text(pos2(x + 18.0, cy), Align2::LEFT_CENTER, crate::tr!("video-live"), font, Color32::WHITE).right();
        }
    } else {
        let g = widgets::time_galley(ui, &super::fmt_running(app.shown_position(), total, app.time_left), font, Color32::WHITE);
        let at = pos2(x + 4.0, cy - g.size().y / 2.0);
        let hit = Rect::from_min_size(at, g.size());
        x = hit.right();
        widgets::time_toggle(ui, hit, at, g, [white(0.9), Color32::WHITE], &mut app.time_left);
    }

    // From the right.
    let mut rx = inner.right() - step / 2.0 + 6.0;
    let mut right = |ui: &mut Ui, key: &str, tip: &str, mark: Mark, on: bool| {
        let r = button(ui, pos2(rx, cy), k, key, tip, mark, on);
        rx -= step;
        r
    };
    let (glyph, tip) = if app.fullscreen { (icon::SHRINK, crate::tr!("player-exit-full-screen")) } else { (icon::EXPAND, crate::tr!("player-full-screen")) };
    if right(ui, "full", &with_key(tip, "F"), Mark::Glyph(glyph), false).clicked() {
        app.set_fullscreen(&ctx, !app.fullscreen);
    }
    if !app.fullscreen && right(ui, "wider", &with_key(crate::tr!("video-wider"), "T"), Mark::Path(WIDER), app.wider).clicked() {
        app.toggle_wide();
    }
    if right(ui, "mini", &with_key(crate::tr!("settings-mini-player"), "I"), Mark::Glyph(icon::PICTURE_IN_PICTURE), false).clicked() {
        app.send_to_corner();
    }
    let gear = right(ui, "gear", crate::tr!("settings-title"), Mark::Glyph(icon::SETTINGS), false);
    let tag = app.player.picture().map_or("", |(w, h)| badge(crate::yt::lines(w, h)));
    if !tag.is_empty() {
        let g = ui.painter().layout_no_wrap(tag.to_owned(), theme::bold(8.5 * k), Color32::WHITE);
        let r = Rect::from_center_size(gear.rect.center() + vec2(10.0, -8.0) * k, g.size() + vec2(5.0, 1.0) * k);
        ui.painter().rect_filled(r, 2.5 * k, theme::RED);
        ui.painter().galley(r.center() - g.size() / 2.0, g, Color32::WHITE);
    }
    settings(app, ui, &gear, picture);
    let on = app.along.track.is_some();
    if (roomy || on) && !app.along.tracks.is_empty() {
        let r = right(ui, "captions", &with_key(crate::tr!("captions"), "C"), Mark::Glyph(icon::CAPTIONS), on);
        if on {
            ui.painter().rect_filled(Rect::from_center_size(r.rect.center() + vec2(0.0, 14.0 * k), vec2(18.0, 2.5) * k), 1.0, app.accent_color());
        }
        if r.clicked() {
            app.toggle_captions();
        }
    }
    if roomy {
        rx = autoplay(app, ui, pos2(rx, cy), k);
    }
    // The chapter, in what's left between them.
    let room = rx - x - 34.0;
    if let Some(name) = app.chapter_at(app.shown_position()).filter(|_| room > 70.0) {
        widgets::text_at(ui, pos2(x + 14.0, cy - 8.5 * k), &format!("•  {name}"), theme::regular(13.0 * k), white(0.85), room);
    }
    t
}

fn with_key(what: &str, key: &str) -> String {
    crate::tr!("player-with-shortcut", action = what, key = key)
}

/// A button's place, with its hover: what's on it is the caller's.
fn blank(ui: &mut Ui, at: egui::Pos2, d: f32, key: &str, tip: &str) -> Response {
    let r = Rect::from_center_size(at, Vec2::splat(d - 2.0));
    let resp = named(ui.interact(r, ui.scope_id().with(("over", key)), Sense::click()), tip).on_hover_cursor(egui::CursorIcon::PointingHand);
    // Not over a menu it has opened.
    let resp = if egui::Popup::is_any_open(ui.ctx()) { resp } else { resp.on_hover_text(tip) };
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
    if h > 0.0 {
        ui.painter().circle_filled(at, r.width() / 2.0, white(0.16 * h));
    }
    widgets::focus_ring(ui, &resp, r, r.width() / 2.0);
    resp
}

pub(super) fn button(ui: &mut Ui, at: egui::Pos2, k: f32, key: &str, tip: &str, mark: Mark, on: bool) -> Response {
    let resp = blank(ui, at, 40.0 * k, key, tip);
    let color = white(if on || resp.hovered() { 1.0 } else { 0.88 });
    let size = if resp.is_pointer_button_down_on() { 18.0 } else { 19.5 } * k;
    match mark {
        Mark::Glyph(g) => icon_at(ui, at, g, size, color),
        Mark::Path(p) => super::vector::lucide(ui, p, at, size + 1.0, color),
    }
    resp
}

/// The volume: its slider comes out beside it while it's pointed at. Where the next thing goes.
pub(super) fn volume(app: &mut App, ui: &mut Ui, at: egui::Pos2, step: f32, k: f32) -> f32 {
    let vol = app.player.volume();
    let glyph = if vol == 0.0 { icon::VOLUME_X } else if vol < 0.5 { icon::VOLUME_1 } else { icon::VOLUME_2 };
    let resp = button(ui, at, k, "volume", &with_key(crate::tr!("ui-mute"), "M"), Mark::Glyph(glyph), false);
    if resp.clicked() {
        app.toggle_mute();
    }
    let (id, w) = (ui.scope_id().with("volume-out"), 84.0 * k);
    let was = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let all = Rect::from_min_max(pos2(at.x - step / 2.0, at.y - step / 2.0), pos2(at.x + step / 2.0 + if was { w } else { 0.0 }, at.y + step / 2.0));
    let out = ui.ctx().pointer_hover_pos().is_some_and(|p| all.contains(p)) || (was && ui.input(|i| i.pointer.any_down()));
    ui.data_mut(|d| d.insert_temp(id, out));
    let t = theme::anim_bool(ui.ctx(), "over-volume", out, 0.15);
    let left = at.x + step / 2.0;
    if t > 0.0 {
        let r = Rect::from_min_size(pos2(left + 4.0, at.y - 10.0), vec2((w - 16.0) * t, 20.0));
        ui.scope(|ui| {
            ui.multiply_opacity(t);
            if t > 0.6 {
                bar::volume_slider(app, ui, r, "over");
            }
        });
    }
    left + w * t
}

/// The switch that has the next video come by itself. Where the next thing goes.
fn autoplay(app: &mut App, ui: &mut Ui, at: egui::Pos2, k: f32) -> f32 {
    let resp = blank(ui, at, 40.0 * k, "autoplay", if app.autoplay { crate::tr!("autoplay-on") } else { crate::tr!("autoplay-off") });
    let t = theme::anim_bool(ui.ctx(), "over-autoplay", app.autoplay, 0.15);
    let track = Rect::from_center_size(at, vec2(30.0, 12.0) * k);
    ui.painter().rect_filled(track, track.height() / 2.0, white(0.35 + 0.2 * t));
    let c = pos2(egui::lerp(track.left() + 6.0 * k..=track.right() - 6.0 * k, t), at.y);
    ui.painter().circle_filled(c, 9.0 * k, white(0.95));
    let ink = Color32::from_gray(20);
    if t > 0.5 {
        widgets::play_triangle(ui, c, 4.0 * k, ink);
    } else {
        widgets::pause_bars(ui, c, 3.6 * k, ink);
    }
    if resp.clicked() {
        app.autoplay = !app.autoplay;
    }
    at.x - 40.0 * k
}

/// The seek bar over `inner`'s width at `y`: cut at the chapters, with what's loaded, the parts
/// to skip, and under the pointer the time, the chapter and a small picture.
fn seek(app: &mut App, ui: &mut Ui, inner: Rect, y: f32, picture: Rect, k: f32) {
    let total = app.length();
    if total <= 0.0 {
        ui.painter().rect_filled(Rect::from_center_size(pos2(inner.center().x, y), vec2(inner.width(), 3.0)), 1.5, theme::RED);
        return;
    }
    let pos = app.shown_position();
    let hit = Rect::from_min_max(pos2(inner.left(), y - 9.0), pos2(inner.right(), y + 7.0));
    let resp = ui.interact(hit, ui.scope_id().with("seek"), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.widget_info(|| egui::WidgetInfo::slider(true, pos.into(), crate::tr!("ui-seek")));
    app.seek_wheel.hover(&resp);
    let x_of = |s: f32| egui::remap_clamp(s, 0.0..=total, inner.x_range());
    let s_of = |x: f32| egui::remap_clamp(x, inner.x_range(), 0.0..=total);
    let h = theme::anim_bool(ui.ctx(), "over-seek", resp.hovered() || resp.dragged(), 0.12);
    let at = resp.interact_pointer_pos().or(resp.hover_pos()).map(|p| s_of(p.x));
    // Looked through with the wheel, or the arrows: what's there shows as it does under the pointer.
    let (at, h) = if at.is_none() && app.seek_drag.is_some() { (app.seek_drag, 1.0) } else { (at, h) };
    let by_hand = resp.interact_pointer_pos().is_some();

    let starts: Vec<f32> = match &app.details {
        Some(Ok(d)) => d.chapters.iter().map(|c| c.0).collect(),
        _ => Vec::new(),
    };
    let loaded = app.player.loaded_to();
    let accent = app.accent_color();
    let p = ui.painter();
    for (from, to) in stretches(starts.into_iter(), total) {
        let under = at.is_some_and(|a| a >= from && a < to) || resp.dragged();
        let thick = (3.5 + 1.5 * h + if under { 2.0 * h } else { 0.0 }) * k;
        // A hair between two chapters.
        let gap = if to < total { 2.0 } else { 0.0 };
        let whole = Rect::from_min_max(pos2(x_of(from), y - thick / 2.0), pos2((x_of(to) - gap).max(x_of(from) + 0.5), y + thick / 2.0));
        let part = |a: f32, b: f32, c: Color32| {
            let r = whole.intersect(Rect::from_x_y_ranges(x_of(a)..=x_of(b), whole.y_range()));
            if r.width() > 0.0 {
                p.rect_filled(r, 1.0, c);
            }
        };
        part(0.0, total, white(0.28));
        part(0.0, loaded, white(0.25));
        for m in app.along.parts.iter().filter(|m| app.skips[m.kind]) {
            part(m.start, m.end, MARKED.gamma_multiply(0.75));
        }
        part(0.0, pos, accent);
    }
    p.circle_filled(pos2(x_of(pos), y), (4.5 + 3.0 * h) * k, accent);

    if let Some(a) = at.filter(|_| h > 0.0) {
        let layer = egui::LayerId::new(egui::Order::Foreground, ui.scope_id().with("seek-tip"));
        let mut tip = ui.new_child(egui::UiBuilder::new().id_salt("seek-tip").layer_id(layer).max_rect(picture));
        tip.set_clip_rect(ui.ctx().content_rect());
        tip.set_opacity(h);
        preview(app, &tip, a, x_of(a), y - 14.0, inner, k);
    }
    let Some(a) = at.filter(|_| by_hand) else { return };
    if resp.dragged_by(egui::PointerButton::Primary) {
        app.seek_drag = Some(a);
    }
    if resp.drag_stopped_by(egui::PointerButton::Primary) || resp.clicked() {
        app.seek_drag = None;
        app.actions.push(Action::Seek(a));
    }
}

/// What the video shows at `a`, over the seek bar at `x`, its foot at `bottom`.
fn preview(app: &App, ui: &Ui, a: f32, x: f32, bottom: f32, inner: Rect, k: f32) {
    let time = widgets::time_galley(ui, &super::fmt_time(a as u32), theme::semibold(13.0), Color32::WHITE);
    let name = app.chapter_at(a).map(|n| widgets::galley(ui, n, theme::semibold(13.0), Color32::WHITE, 220.0 * k));
    let mut y = bottom;
    let w = time.size().x.max(name.as_ref().map_or(0.0, |g| g.size().x)) + 16.0;
    let h = time.size().y + name.as_ref().map_or(0.0, |g| g.size().y + 2.0) + 8.0;
    let fit = |w: f32| x.clamp(inner.left() + w / 2.0, (inner.right() - w / 2.0).max(inner.left() + w / 2.0));
    let chip = Rect::from_min_max(pos2(fit(w) - w / 2.0, y - h), pos2(fit(w) + w / 2.0, y));
    ui.painter().rect_filled(chip, 6.0, Color32::from_black_alpha(205));
    let mut ty = chip.top() + 4.0;
    for g in name.into_iter().chain([time]) {
        let size = g.size();
        ui.painter().galley(pos2(chip.center().x - size.x / 2.0, ty), g, Color32::WHITE);
        ty += size.y + 2.0;
    }
    y = chip.top() - 6.0;
    if let Some(b) = &app.along.board {
        let (url, [u0, v0, u1, v1]) = b.at(a);
        let size = vec2(100.0 * b.shape, 100.0) * k;
        let shot = Rect::from_min_size(pos2(fit(size.x) - size.x / 2.0, y - size.y), size);
        ui.painter().rect_filled(shot.expand(2.0), 7.0, white(0.9));
        ui.painter().rect_filled(shot, 5.0, Color32::from_gray(24));
        widgets::paint_remote(ui, &url, shot, 5.0, Rect::from_min_max(pos2(u0, v0), pos2(u1, v1)), Color32::WHITE);
    }
}

// ------------------------------------------------------------------ the gear's menu

#[derive(Clone, Copy, Default, PartialEq)]
enum Menu {
    #[default]
    All,
    Quality,
    Speed,
    Captions,
    CaptionSize,
    Voice,
    Sleep,
}

const ROW: f32 = 38.0;

/// The gear's menu: switches, and rows that lead to a list of their own.
pub(super) fn settings(app: &mut App, ui: &Ui, gear: &Response, picture: Rect) {
    let id = gear.id.with("menu");
    if !egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(gear)) {
        ui.data_mut(|d| d.remove::<Menu>(id));
    }
    let max = (picture.height() * 0.72).max(150.0);
    widgets::menu_popup(gear).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).align(egui::RectAlign::TOP_END).show(|ui| {
        widgets::menu_body(ui, 320.0);
        let menu = ui.data(|d| d.get_temp::<Menu>(id)).unwrap_or_default();
        let go = |ui: &Ui, to: Menu| {
            ui.data_mut(|d| d.insert_temp(id, to));
            ui.ctx().request_repaint();
        };
        let called = |lines: u32| match badge(lines) {
            "" => format!("{lines}p"),
            tag => format!("{lines}p {tag}"),
        };
        let playing = app.player.picture().map(|(w, h)| crate::yt::lines(w, h));
        let auto = match playing {
            Some(l) if app.quality == 0 => crate::tr!("video-quality-now", quality = called(l)),
            _ => crate::tr!("video-quality-auto").to_owned(),
        };
        let speed = app.player.speed();
        let speed_label = |s: f32| if s == 1.0 { crate::tr!("speed-normal").to_owned() } else { speed_name(s) };
        let sizes = [crate::tr!("size-small"), crate::tr!("speed-normal"), crate::tr!("size-large"), crate::tr!("size-huge")];
        let size = CAPTION_SIZES.iter().position(|s| *s == app.caption_size).map_or(sizes[1], |i| sizes[i]);
        if menu == Menu::All {
            let voices = app.player.voices();
            let quality = if app.quality == 0 { auto.clone() } else { called(kept(app).unwrap_or(app.quality)) };
            let off = crate::tr!("captions-off");
            let subs = app.along.track.as_ref().map_or(off, |t| t.name.as_str()).to_owned();
            let sleep = app.sleep_left().unwrap_or_else(|| off.to_owned());
            let voice = voices.iter().find(|(_, on)| *on).map(|(n, _)| n.clone()).unwrap_or_default();
            let leads = [
                (Menu::Voice, icon::SPEAKS, crate::tr!("voice"), voice, voices.len() > 1),
                (Menu::Captions, icon::CAPTIONS, crate::tr!("captions"), subs, !app.along.tracks.is_empty()),
                (Menu::Sleep, icon::MOON, crate::tr!("sleep"), sleep, true),
                (Menu::Speed, icon::GAUGE, crate::tr!("speed"), speed_label(speed), true),
                (Menu::Quality, icon::SLIDERS, crate::tr!("video-quality"), quality, true),
            ];
            let tall = ((4 + leads.iter().filter(|l| l.4).count()) as f32 * (ROW + 2.0)).min(max);
            egui::ScrollArea::vertical().id_salt("all").max_height(tall).min_scrolled_height(tall).auto_shrink([false, true]).show(ui, |ui| {
                let was = (app.even, app.fill);
                switch(ui, icon::WAVES, crate::tr!("stable-volume"), &mut app.even);
                switch(ui, icon::GLOW, crate::tr!("ambient"), &mut app.ambient);
                switch(ui, icon::REPEAT, crate::tr!("loop"), &mut app.looping);
                switch(ui, icon::FILL, crate::tr!("fill"), &mut app.fill);
                if was.0 != app.even {
                    app.player.set_even(app.even);
                }
                if was.1 != app.fill {
                    app.player.set_fill(app.fill);
                }
                for (to, glyph, name, value, there) in leads {
                    if there && line(ui, glyph, name, &value) {
                        go(ui, to);
                    }
                }
            });
            return;
        }
        let title = match menu {
            Menu::Quality => crate::tr!("video-quality"),
            Menu::Speed => crate::tr!("speed"),
            Menu::Voice => crate::tr!("voice"),
            Menu::Sleep => crate::tr!("sleep"),
            Menu::CaptionSize => crate::tr!("captions-size"),
            _ => crate::tr!("captions"),
        };
        if back(ui, title) {
            go(ui, if menu == Menu::CaptionSize { Menu::Captions } else { Menu::All });
        }
        if menu == Menu::Speed {
            fine_speed(app, ui);
        }
        if menu == Menu::Captions && line(ui, icon::LETTERS, crate::tr!("captions-size"), size) {
            go(ui, Menu::CaptionSize);
        }
        let voices = if menu == Menu::Voice { app.player.voices() } else { Vec::new() };
        let mut done = false;
        let rows = match menu {
            Menu::Quality => app.qualities.len() + 1,
            Menu::Speed => SPEEDS.len(),
            Menu::Voice => voices.len(),
            Menu::Sleep => SLEEPS.len() + 2,
            Menu::CaptionSize => CAPTION_SIZES.len(),
            _ => app.along.tracks.len() + 1,
        };
        // As tall as its rows from the first: the menu before it may have been shorter, and the
        // room it left would be all this got.
        let tall = (rows as f32 * 36.0).min(max - 70.0).max(100.0);
        egui::ScrollArea::vertical().id_salt(title).max_height(tall).min_scrolled_height(tall).auto_shrink([false, true]).show(ui, |ui| {
            let mut row = |ui: &mut Ui, label: &str, on: bool| {
                let hit = pages::option_row(ui, label, on).clicked();
                done |= hit;
                hit
            };
            match menu {
                Menu::Quality => {
                    for q in app.qualities.clone() {
                        if row(ui, &called(q.lines), app.quality != 0 && Some(q.lines) == kept(app)) {
                            app.set_quality(q.lines);
                        }
                    }
                    if row(ui, &auto, app.quality == 0) {
                        app.set_quality(0);
                    }
                }
                Menu::Speed => {
                    for s in SPEEDS {
                        if row(ui, &speed_label(s), s == speed) {
                            app.player.set_speed(s);
                        }
                    }
                }
                Menu::Voice => {
                    for (i, (name, on)) in voices.iter().enumerate() {
                        if ui.push_id(i, |ui| row(ui, name, *on)).inner {
                            app.player.pick_voice(i);
                        }
                    }
                }
                Menu::Sleep => {
                    if row(ui, crate::tr!("captions-off"), app.sleep.is_none()) {
                        app.sleep = None;
                    }
                    for m in SLEEPS {
                        if row(ui, &crate::tr!("sleep-minutes", count = m), false) {
                            app.sleep = Some(next::Sleep::At(super::clock() + f64::from(m) * 60.0));
                        }
                    }
                    if row(ui, crate::tr!("sleep-end"), app.sleep == Some(next::Sleep::End)) {
                        app.sleep = Some(next::Sleep::End);
                    }
                }
                Menu::CaptionSize => {
                    for (s, name) in CAPTION_SIZES.into_iter().zip(sizes) {
                        if row(ui, name, s == app.caption_size) {
                            app.caption_size = s;
                        }
                    }
                }
                _ => {
                    if row(ui, crate::tr!("captions-off"), app.along.track.is_none()) {
                        app.pick_captions(None);
                    }
                    for t in app.along.tracks.clone() {
                        if row(ui, &t.name, app.along.track.as_ref() == Some(&t)) {
                            app.pick_captions(Some(t));
                        }
                    }
                }
            }
        });
        if done {
            ui.close();
        }
    });
}

/// − and + around the speed: a tenth at a time.
fn fine_speed(app: &mut App, ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::hover());
    let speed = app.player.speed();
    ui.painter().text(r.center(), Align2::CENTER_CENTER, speed_name(speed), theme::bold(19.0), theme::text());
    for up in [false, true] {
        let name = if up { crate::tr!("speed-up") } else { crate::tr!("speed-down") };
        let c = pos2(if up { r.right() - 30.0 } else { r.left() + 30.0 }, r.center().y);
        let hit = Rect::from_center_size(c, Vec2::splat(36.0));
        let resp = named(ui.interact(hit, ui.scope_id().with(("fine", up)), Sense::click()), name).on_hover_cursor(egui::CursorIcon::PointingHand);
        let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
        ui.painter().circle_filled(c, if resp.is_pointer_button_down_on() { 16.5 } else { 18.0 }, theme::glass(0.12 + 0.10 * h));
        let pen = egui::Stroke::new(2.0, theme::text());
        ui.painter().hline(c.x - 6.0..=c.x + 6.0, c.y, pen);
        if up {
            ui.painter().vline(c.x, c.y - 6.0..=c.y + 6.0, pen);
        }
        if resp.clicked() {
            app.player.set_speed(nudged(speed, up));
        }
    }
}

/// What can be done with the video that plays, for a right click on it and the row under it.
pub(super) fn video_menu(app: &mut App, ui: &mut Ui) {
    let Some(v) = app.current().cloned() else { return };
    widgets::menu_body(ui, 230.0);
    let at = app.shown_position();
    if widgets::menu_action(ui, icon::REPEAT, if app.looping { crate::tr!("loop-stop") } else { crate::tr!("loop") }) {
        app.toggle_loop();
    }
    if !v.live && widgets::menu_action(ui, icon::MIX, crate::tr!("mix-start")) {
        app.play(v.as_mix(), None);
    }
    if widgets::menu_action(ui, icon::PICTURE_IN_PICTURE, crate::tr!("pop-out")) {
        app.actions.push(Action::Mini(true));
    }
    if widgets::menu_action(ui, icon::LIST_PLUS, crate::tr!("save-to")) {
        app.dialog = Some(super::dialogs::Dialog::Save(v.clone(), String::new()));
    }
    if !v.live && widgets::menu_action(ui, icon::DOWNLOAD, crate::tr!("download")) {
        app.ask_download(v.clone());
    }
    if let Some(id) = v.channel_id.clone()
        && widgets::menu_action(ui, icon::CHEVRON_RIGHT, crate::tr!("video-channel"))
    {
        app.actions.push(Action::Go(super::Page::Channel(id)));
    }
    share_menu(app, ui, &v, at);
}

/// Its link, from the start or from here, or its page in the browser.
pub(super) fn share_menu(app: &mut App, ui: &mut Ui, v: &crate::model::Video, at: f32) {
    let link = crate::link::watch_url(&v.id);
    let from = format!("{link}&t={}s", at as u32);
    let mut copied = None;
    if widgets::menu_action(ui, icon::LINK, crate::tr!("ui-copy-link")) {
        copied = Some(link);
    }
    if at >= 1.0 && widgets::menu_action(ui, icon::CLOCK, &crate::tr!("copy-link-at", time = super::fmt_time(at as u32))) {
        copied = Some(from.clone());
    }
    if widgets::menu_action(ui, icon::EXTERNAL, crate::tr!("open-on-youtube")) {
        app.player.pause();
        ui.ctx().open_url(egui::OpenUrl::new_tab(from));
    }
    if let Some(c) = copied {
        ui.ctx().copy_text(c);
        app.toast(crate::tr!("link-copied"));
    }
}

/// The quality kept to, should the one wanted not be there.
fn kept(app: &App) -> Option<u32> {
    app.qualities.iter().find(|q| q.lines <= app.quality).or(app.qualities.last()).map(|q| q.lines)
}

/// A menu's row with its icon, lit as it's pointed at: where it is, and its click.
fn row(ui: &mut Ui, glyph: char, name: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    let resp = named(resp, name).on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
    ui.painter().rect_filled(rect, theme::menu_item_radius(), theme::glass(0.08 * h));
    icon_at(ui, pos2(rect.left() + 20.0, rect.center().y), glyph, 17.0, theme::text());
    resp
}

/// A menu's row that leads on, with what's picked there now.
fn line(ui: &mut Ui, glyph: char, name: &str, value: &str) -> bool {
    let resp = row(ui, glyph, name);
    let rect = resp.rect;
    let name = widgets::text_at(ui, pos2(rect.left() + 42.0, rect.center().y - 9.0), name, theme::regular(14.0), theme::text(), rect.width() * 0.5);
    let g = widgets::galley(ui, value, theme::regular(13.5), theme::text_dim(), rect.right() - 34.0 - name.right() - 12.0);
    ui.painter().galley(pos2(rect.right() - 30.0 - g.size().x, rect.center().y - g.size().y / 2.0), g, theme::text_dim());
    icon_at(ui, pos2(rect.right() - 16.0, rect.center().y), icon::CHEVRON_RIGHT, 15.0, theme::text_dim());
    resp.clicked()
}

/// A menu's row that's on or off.
fn switch(ui: &mut Ui, glyph: char, name: &str, on: &mut bool) {
    let resp = row(ui, glyph, name);
    if resp.clicked() {
        *on = !*on;
    }
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, *on, name));
    let rect = resp.rect;
    widgets::text_at(ui, pos2(rect.left() + 42.0, rect.center().y - 9.0), name, theme::regular(14.0), theme::text(), rect.width() - 104.0);
    let t = theme::anim_bool(ui.ctx(), resp.id.with("on"), *on, 0.15);
    let track = Rect::from_center_size(pos2(rect.right() - 28.0, rect.center().y), vec2(36.0, 20.0));
    ui.painter().rect_filled(track, 10.0, theme::glass(0.12 + 0.24 * t));
    ui.painter().circle_filled(pos2(egui::lerp(track.left() + 10.0..=track.right() - 10.0, t), track.center().y), 7.5, theme::lerp_color(Color32::from_gray(170), Color32::WHITE, t));
}

fn back(ui: &mut Ui, title: &str) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0), Sense::click());
    let resp = named(resp, crate::tr!("nav-back")).on_hover_cursor(egui::CursorIcon::PointingHand);
    let c = if resp.hovered() { theme::text() } else { theme::text_dim() };
    icon_at(ui, pos2(rect.left() + 16.0, rect.center().y), icon::CHEVRON_LEFT, 16.0, c);
    widgets::text_at(ui, pos2(rect.left() + 32.0, rect.center().y - 9.0), title, theme::semibold(14.0), theme::text(), rect.width() - 44.0);
    ui.painter().hline(rect.shrink2(vec2(8.0, 0.0)).x_range(), rect.bottom(), egui::Stroke::new(1.0, theme::glass(0.1)));
    resp.clicked()
}

// ------------------------------------------------------------------ on the picture

/// The subtitles, `lift` higher than they'd be by themselves.
pub(super) fn captions(app: &App, ui: &Ui, picture: Rect, lift: f32) {
    let Some(text) = crate::extras::said(&app.along.lines, app.shown_position()) else { return };
    let size = (picture.width() / 42.0).clamp(11.0, 34.0) * app.caption_size;
    let mut y = picture.bottom() - picture.height() * 0.045 - lift;
    let lines: Vec<&str> = text.lines().collect();
    for l in lines.iter().rev() {
        let g = widgets::galley_wrapped_based(ui, l, theme::semibold(size), Color32::WHITE, picture.width() * 0.8, 3, None);
        let r = Rect::from_min_size(pos2(picture.center().x - g.size().x / 2.0, y - g.size().y), g.size());
        ui.painter().rect_filled(r.expand2(vec2(size * 0.35, size * 0.1)), size * 0.2, Color32::from_black_alpha(190));
        ui.painter().galley(r.min, g, Color32::WHITE);
        y = r.top() - size * 0.25;
    }
}

/// A few words near the top of the picture, `a` of the way in.
pub(super) fn label(ui: &Ui, picture: Rect, said: &str, a: f32) {
    let g = ui.painter().layout_no_wrap(said.to_owned(), theme::bold(18.0), white(a));
    let r = Rect::from_center_size(pos2(picture.center().x, picture.top() + (picture.height() * 0.12).max(30.0)), g.size() + vec2(26.0, 14.0));
    ui.painter().rect_filled(r, r.height() / 2.0, Color32::from_black_alpha((170.0 * a) as u8));
    ui.painter().galley(r.center() - g.size() / 2.0, g, white(a));
}

/// What a click or a key just did.
pub(super) fn flashed(app: &mut App, ui: &Ui, picture: Rect) {
    let Some((what, since)) = app.flashed else { return };
    let t = ((super::clock() - since) / FLASH_SECS) as f32;
    if t >= 1.0 {
        app.flashed = None;
        return;
    }
    ui.ctx().request_repaint();
    let a = (1.0 - t).powf(0.7);
    let d = (picture.width() * 0.045).clamp(20.0, 44.0);
    let ink = white(a);
    let p = ui.painter();
    if matches!(what, Flash::Volume | Flash::Speed) {
        let said = if what == Flash::Volume { format!("{}%", (app.player.volume() * 100.0).round()) } else { speed_name(app.player.speed()) };
        return label(ui, picture, &said, a);
    }
    let side = match what {
        Flash::Back => -0.3,
        Flash::On => 0.3,
        _ => 0.0,
    };
    let c = picture.center() + vec2(picture.width() * side, 0.0);
    p.circle_filled(c, d * (0.9 + 0.35 * theme::ease_out(t)), Color32::from_black_alpha((150.0 * a) as u8));
    match what {
        Flash::Play => widgets::play_triangle(ui, c, d * 0.42, ink),
        Flash::Pause => widgets::pause_bars(ui, c, d * 0.4, ink),
        _ => {
            let word = if what == Flash::Back { "−10" } else { "+10" };
            p.text(c, Align2::CENTER_CENTER, word, theme::bold(d * 0.5), ink);
        }
    }
}

/// Played to its end, with nothing to follow: a button to see it again.
fn again(ui: &Ui, picture: Rect) -> Response {
    let r = Rect::from_center_size(picture.center(), Vec2::splat(72.0));
    let resp = named(ui.interact(r, ui.scope_id().with("again"), Sense::click()), crate::tr!("video-again")).on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
    ui.painter().circle_filled(r.center(), 36.0, Color32::from_black_alpha((150.0 + 60.0 * h) as u8));
    super::vector::lucide(ui, AGAIN, r.center(), 30.0, Color32::WHITE);
    resp
}

/// At the end of one with another to follow: which, in how long, and a way out.
fn up_next(app: &mut App, ui: &mut Ui, picture: Rect, radius: f32) {
    let (Some(v), Some(since)) = (app.upcoming().cloned(), app.along.ended) else { return };
    let left = (app.wait() - (super::clock() - since)).max(0.0);
    ui.painter().rect_filled(picture, radius, Color32::from_black_alpha(190));
    let (c, w) = (picture.center(), picture.width() - 48.0);
    let small = picture.height() < 260.0;
    let mut y = c.y - if small { 50.0 } else { 124.0 };
    let middle = |ui: &Ui, y: &mut f32, text: &str, font: egui::FontId, color: Color32| {
        let g = widgets::galley(ui, text, font, color, w);
        ui.painter().galley(pos2(c.x - g.size().x / 2.0, *y), g.clone(), color);
        *y += g.size().y + 8.0;
    };
    middle(ui, &mut y, &crate::tr!("up-next-in", secs = left.ceil()), theme::regular(14.0), white(0.75));
    if !small {
        let thumb = Rect::from_min_size(pos2(c.x - 88.0, y + 2.0), vec2(176.0, 99.0));
        widgets::paint_thumb(ui, thumb, &v.thumbs, 8.0, (176.0 * ui.ctx().pixels_per_point()) as u32);
        y = thumb.bottom() + 12.0;
    }
    middle(ui, &mut y, &v.title, theme::semibold(16.0), Color32::WHITE);
    let (no, yes) = (crate::tr!("up-next-cancel"), crate::tr!("up-next-now"));
    let wide = widgets::pill_width(ui, no, None) + widgets::pill_width(ui, yes, None) + 10.0;
    let mut row = ui.new_child(egui::UiBuilder::new().id_salt("up-next").max_rect(Rect::from_min_size(pos2(c.x - wide / 2.0, y + 6.0), vec2(wide + 20.0, 40.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    row.spacing_mut().item_spacing.x = 10.0;
    if widgets::pill(&mut row, no, None, false).clicked() {
        app.along.stay = true;
    }
    if widgets::pill(&mut row, yes, None, true).clicked() {
        app.play_next();
    }
}

// ------------------------------------------------------------------ the video in the corner

/// Where the video in the corner goes, over a player bar `bar_h` high.
/// `at`: which corner, left and top.
/// `tall`: a Short's.
fn corner_rect(screen: Rect, bar_h: f32, at: [bool; 2], tall: bool) -> Rect {
    let w = (screen.width() * 0.26).clamp(250.0, 420.0);
    let size = if tall { vec2(1.0, 16.0 / 9.0) * w.min(270.0).min(screen.height() * 0.36).max(236.0) } else { vec2(w, w * 9.0 / 16.0) };
    let x = if at[0] { screen.left() + 18.0 } else { screen.right() - 18.0 - w };
    let y = if at[1] { screen.top() + super::titlebar::HEIGHT + 8.0 } else { screen.bottom() - bar_h - 16.0 - size.y };
    Rect::from_min_size(pos2(x, y), size)
}

/// Whether the video plays in the corner now: its view closed, and nothing that wants the room.
pub(super) fn cornered(app: &App) -> bool {
    // A Short only when it's sent there: it would go round and round.
    (app.corner && !app.shorts.on || app.corner_asked) && !app.corner_shut && !app.watching && !app.settings_open && app.video.is_some() && app.video_error.is_none() && (crate::shader::can_cut() || !cfg!(target_os = "macos"))
}

/// Beside a play button at `c`: 10 seconds back and on, `step` from it, and past them the video
/// before and the next. Whether one was clicked.
pub(super) fn beside(app: &mut App, ui: &mut Ui, c: egui::Pos2, step: f32, d: f32) -> bool {
    let mut hit = false;
    for back in [true, false] {
        let side = if back { -1.0 } else { 1.0 };
        let r = Rect::from_center_size(c + vec2(side * step, 0.0), Vec2::splat(d));
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("beside", back)).max_rect(r));
        if widgets::skip_button(&mut child, back, d - 16.0).clicked() {
            app.skip(back);
            hit = true;
        }
        let there = if back { app.has_previous() } else { app.upcoming().is_some() };
        let (name, glyph) = if back { (crate::tr!("video-previous"), icon::SKIP_BACK) } else { (crate::tr!("video-next-short"), icon::SKIP_FORWARD) };
        let mut other = ui.new_child(egui::UiBuilder::new().id_salt(("other", back)).max_rect(ui.max_rect()));
        if !there {
            other.multiply_opacity(0.4);
        }
        if button(&mut other, c + vec2(side * (step + d + 4.0), 0.0), d / 40.0, if back { "previous" } else { "next" }, name, Mark::Glyph(glyph), false).clicked() {
            if back { app.play_previous() } else { app.play_next() }
            hit = true;
        }
    }
    hit
}

/// The video in the corner of the pages: a click brings its view back.
pub(super) fn corner(app: &mut App, ctx: &egui::Context, now: f64) {
    // Beside the sidebar, whose rows it would cover.
    let side = if shell::is_rail(app) { shell::rail_w(app) } else { shell::sidebar_w(app, ctx) };
    let (screen, bar_h) = (ctx.content_rect(), app.bar_height());
    let screen = screen.with_min_x(screen.left() + side);
    let (home, off_id) = (corner_rect(screen, bar_h, app.corner_at, app.shorts.on), egui::Id::unique("corner-off"));
    // Carried by the pointer, or gliding to the corner it was let go near.
    let off: egui::Vec2 = ctx.data(|d| d.get_temp(off_id)).unwrap_or_default();
    let r = home.translate(off);
    let radius = theme::thumb_radius() * 1.4;
    let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::unique("corner"));
    egui::Area::new(layer.id).order(layer.order).fixed_pos(r.min).constrain(false).show(ctx, |ui| {
        ui.set_clip_rect(ctx.content_rect());
        let resp = ui.allocate_rect(r, Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let resp = named(resp, crate::tr!("video-open"));
        let mut to = off;
        if resp.dragged() {
            to += resp.drag_delta();
        } else if resp.drag_stopped() {
            app.corner_at = [r.center().x < screen.center().x, r.center().y < screen.center().y];
            to = r.min - corner_rect(screen, bar_h, app.corner_at, app.shorts.on).min;
            ctx.request_repaint();
        } else if off != Vec2::ZERO {
            to *= (-14.0 * ui.input(|i| i.stable_dt).min(0.05)).exp();
            if to.length() < 0.5 || theme::anim_off() {
                to = Vec2::ZERO;
            }
            ctx.request_repaint();
        }
        if to != off {
            ctx.data_mut(|d| d.insert_temp(off_id, to));
        }
        widgets::soft_shadow(ui, r, radius, 28.0, 0.5);
        watch::picture(app, ui, r, radius, true, now);
        captions(app, ui, r, 0.0);
        flashed(app, ui, r);
        let over = ctx.pointer_hover_pos().is_some_and(|p| r.contains(p)) && ctx.layer_id_at(ctx.pointer_hover_pos().unwrap_or_default()) == Some(layer);
        let t = theme::anim_bool(ctx, "corner-over", over, 0.15);
        let mut clicked = resp.clicked();
        if t > 0.0 {
            let mut top = ui.new_child(egui::UiBuilder::new().id_salt("corner-over").max_rect(r));
            top.multiply_opacity(t);
            top.painter().rect_filled(r, radius, Color32::from_black_alpha(115));
            if button(&mut top, pos2(r.right() - 24.0, r.top() + 24.0), 0.85, "corner-shut", crate::tr!("corner-hide"), Mark::Glyph(icon::X), false).clicked() {
                app.corner_shut = true;
                clicked = false;
            }
            if button(&mut top, pos2(r.left() + 24.0, r.top() + 24.0), 0.85, "corner-mini", crate::tr!("pop-out"), Mark::Glyph(icon::PICTURE_IN_PICTURE), false).clicked() {
                app.actions.push(Action::Mini(true));
                clicked = false;
            }
            let playing = app.playing() || app.buffering();
            let p = blank(&mut top, r.center(), 52.0, "corner-play", if playing { crate::tr!("ui-pause") } else { crate::tr!("ui-play") });
            if playing {
                widgets::pause_bars(&top, r.center(), 12.0, Color32::WHITE);
            } else {
                widgets::play_triangle(&top, r.center(), 13.0, Color32::WHITE);
            }
            if p.clicked() {
                app.toggle();
                clicked = false;
            }
            clicked &= !beside(app, &mut top, r.center(), 50.0, 38.0);
        }
        let total = app.length();
        if total > 0.0 {
            // Clear of the round corners.
            let line = Rect::from_min_max(pos2(r.left() + radius, r.bottom() - 3.0), pos2(r.right() - radius, r.bottom()));
            ui.painter().rect_filled(line, 1.0, white(0.3));
            ui.painter().rect_filled(line.with_max_x(line.left() + line.width() * app.shown_position() / total), 1.0, app.accent_color());
        }
        if clicked {
            app.actions.push(Action::Watch(true));
        }
    });
    ctx.move_to_top(layer);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_is_cut_at_the_chapters_inside_it() {
        assert_eq!(stretches([].into_iter(), 60.0), [(0.0, 60.0)]);
        assert_eq!(stretches([0.0, 20.0, 45.0, 90.0].into_iter(), 60.0), [(0.0, 20.0), (20.0, 45.0), (45.0, 60.0)]);
    }

    #[test]
    fn the_speed_goes_by_tenths_and_stops_at_its_ends() {
        let mut s = 1.0;
        for want in [1.1, 1.2, 1.3] {
            s = nudged(s, true);
            assert_eq!(s, want);
        }
        assert_eq!((nudged(1.25, true), nudged(1.25, false)), (1.3, 1.2));
        assert_eq!((nudged(4.0, true), nudged(0.2, false), nudged(1.0, false)), (4.0, 0.2, 0.9));
        assert_eq!((speed_name(1.1), speed_name(2.0)), ("1.1×".to_owned(), "2×".to_owned()));
        // From one end to the other, never stuck.
        let (mut s, mut n) = (0.2, 0);
        while s < 4.0 {
            assert!(nudged(s, true) > s);
            (s, n) = (nudged(s, true), n + 1);
        }
        assert_eq!(n, 38);
    }

    #[test]
    fn the_corner_keeps_off_the_edges_and_the_bar() {
        for w in [760.0, 1360.0, 3000.0] {
            let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(w, 700.0));
            for at in [[false, false], [true, false], [false, true], [true, true]] {
                let r = corner_rect(screen, 84.0, at, false);
                assert!(screen.contains_rect(r) && r.bottom() <= 700.0 - 84.0 && (r.width() / r.height() - 16.0 / 9.0).abs() < 0.01);
                assert_eq!([r.center().x < screen.center().x, r.center().y < screen.center().y], at);
            }
        }
    }
}

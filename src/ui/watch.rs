//! The video's view: a sheet over the pages, with the picture, and under it the title, the
//! channel and the description; what's up next is beside them, or below in a narrow window.
//! Its controls are on the picture itself (`controls.rs`), in full screen too.
//!
//! On a Mac the picture is Apple's own player in a view *under* everything drawn here, which
//! is cut away where it shows (`shader::cut`). Where that can't be, its view goes *above*
//! everything, so nothing may be drawn over it: while a menu or a dialog is up it steps aside
//! for the video's thumbnail, and so it does while the sheet slides.

use egui::{Color32, Rect, RichText, Sense, Ui, Vec2, pos2, vec2};

use super::videos::{self, Pick};
use super::widgets;
use super::controls::{self, Flash};
use super::{Action, App, comments, titlebar};
use crate::browse::Goes;
use crate::shader::{self, Params};
use crate::theme::{self, icon};

/// What's kept in sight under the picture, for the title and channel.
const FOOT: f32 = 128.0;
const SIDE: f32 = 28.0;
/// What's kept in sight under the wide one, and how much of the window it has while what's
/// under it is read.
const WIDE_FOOT: f32 = 92.0;
const READING: f32 = 0.46;
/// The window's width from which what's up next is beside the picture, and how wide it is.
const WIDE: f32 = 980.0;
const NEXT_W: std::ops::RangeInclusive<f32> = 300.0..=420.0;
/// How much of a description shows before "Show more", characters.
const BRIEF: usize = 280;

/// The layer it's on, which the player bar's is kept just above.
pub(super) fn layer() -> egui::LayerId {
    egui::LayerId::new(egui::Order::Middle, egui::Id::unique("watch"))
}

/// The volume was changed over the picture: its number shows on the bar.
pub(super) fn wake(ctx: &egui::Context) {
    ctx.request_repaint();
}

/// The largest 16:9 rect in `room`, in its middle.
fn fitted(room: Rect) -> Rect {
    let w = room.width().min(room.height() * 16.0 / 9.0).max(0.0);
    Rect::from_center_size(room.center(), vec2(w, w * 9.0 / 16.0))
}

/// The video's view is under what's drawn here.
pub(super) fn under() -> bool {
    shader::can_cut()
}

/// Something is open that the picture would cover.
fn covered(app: &App, ctx: &egui::Context) -> bool {
    !under() && (app.dialog.is_some() || app.drawer.up() || app.palette.is_open() || app.hotkeys.capturing() || egui::Popup::is_any_open(ctx) || ctx.memory(|m| m.top_modal_layer()).is_some())
}

/// `np`: how far it's slid up, 0 to 1.
pub(super) fn overlay(app: &mut App, ctx: &egui::Context, np: f32, now: f64) {
    let screen = ctx.content_rect();
    let sheet = screen.translate(vec2(0.0, (1.0 - np) * screen.height()));
    egui::Area::new(layer().id).order(layer().order).fixed_pos(screen.min).constrain(false).show(ctx, |ui| {
        ui.set_clip_rect(screen);
        // Takes the pointer from the pages under it.
        ui.allocate_rect(screen, Sense::click_and_drag());
        backdrop(app, ui, screen, sheet);
        if app.shorts.on {
            super::shorts::view(app, ui, sheet, np, now);
            return;
        }
        if app.fullscreen {
            stage(app, ui, sheet, np, now);
            return;
        }
        // Under a video's view that's over everything, the buttons would be out of sight.
        let wide = app.wider;
        let picture = if wide {
            wide_picture(app, ctx, if under() { sheet } else { sheet.with_min_y(sheet.top() + titlebar::HEIGHT) })
        } else {
            let room = Rect::from_min_max(pos2(sheet.left() + SIDE, sheet.top() + titlebar::HEIGHT), pos2(sheet.right() - SIDE, sheet.bottom()));
            top_of(columns(room).0)
        };
        let painter = ui.painter().with_clip_rect(sheet);
        if wide {
            app.glow_under(&painter, picture, sheet.bottom(), now);
        } else {
            app.glow_around(&painter, picture, theme::thumb_radius() * 1.5, now);
        }
        if !wide {
            header(app, ui, sheet);
        }
        stage(app, ui, picture, np, now);
        if wide {
            // On the picture, and there while its own controls are.
            let t = if under() { app.over_t.max(1.0 - np) } else { 1.0 };
            if t > 0.0 && under() {
                super::shell::smooth_vgradient(ui.painter(), picture.with_max_y(picture.top() + 90.0), Color32::from_black_alpha((170.0 * t) as u8), Color32::TRANSPARENT);
            }
            let mut top = ui.new_child(egui::UiBuilder::new().id_salt("wide-top").max_rect(sheet));
            top.multiply_opacity(t);
            if t > 0.0 {
                header(app, &mut top, sheet);
            }
        }
        let below = Rect::from_min_max(pos2(sheet.left() + SIDE, if wide { picture.bottom() + 6.0 } else { sheet.top() + titlebar::HEIGHT }), pos2(sheet.right() - SIDE, sheet.bottom()));
        let (left, next) = columns(below);
        // Before the lists take it.
        let turned = ctx.input(|i| i.smooth_scroll_delta.y);
        // Moves with the sheet, and only takes clicks once it's up.
        let about = left.with_min_y(picture.bottom() + 6.0);
        let (mut pick, mut down) = scrolled(ui, about, "watch-about", |ui| about_video(app, ui, next.is_none()));
        if let Some(r) = next {
            let (p, d) = scrolled(ui, if wide { r.with_min_y(r.top() + 8.0) } else { r }, "watch-next", |ui| up_next(app, ui));
            pick = p.or(pick);
            down = down.max(d);
        }
        if wide {
            // Scrolled into, what's under it gets more of the window; back at its top, less.
            let on = ctx.input(|i| i.pointer.hover_pos().is_some_and(|p| p.y > picture.bottom()));
            if on && turned < -0.5 {
                app.wide_reading = true;
            } else if on && turned > 0.5 && down <= 0.5 {
                app.wide_reading = false;
            }
        }
        if let Some(p) = pick {
            p.run(app);
        }
    });
}

/// As wide as the window, and as high as the video's own shape makes it, but for what's kept
/// in sight under it.
fn wide_picture(app: &mut App, ctx: &egui::Context, room: Rect) -> Rect {
    let shape = app.player.picture().map_or(16.0 / 9.0, |(w, h)| w as f32 / h as f32);
    let t = theme::anim_bool(ctx, "wide-reading", app.wide_reading, 0.25);
    app.sliding |= t > 0.0 && t < 1.0;
    let whole = wide_height(room, shape);
    room.with_max_y(room.top() + egui::lerp(whole..=whole.min((room.height() * READING).max(200.0)), t))
}

fn wide_height(room: Rect, shape: f32) -> f32 {
    // One on its side, or a strip, gets a usable height all the same.
    (room.width() / shape.clamp(1.2, 2.6)).min(room.height() - WIDE_FOOT).max(120.0)
}

/// The picture's column in `room`, and what's up next's beside it if there's the width.
fn columns(room: Rect) -> (Rect, Option<Rect>) {
    if room.width() + 2.0 * SIDE < WIDE {
        return (room, None);
    }
    let w = (room.width() * 0.29).clamp(*NEXT_W.start(), *NEXT_W.end());
    (room.with_max_x(room.right() - w - 24.0), Some(room.with_min_x(room.right() - w)))
}

/// The picture at the top of `column`, room left under it.
fn top_of(column: Rect) -> Rect {
    let r = fitted(column.with_max_y((column.bottom() - FOOT).max(column.top() + 90.0)));
    r.translate(vec2(0.0, column.top() - r.top()))
}

/// `add` in `rect`, scrolling, from its top again with each video. Also how far it's scrolled.
pub(super) fn scrolled<R>(ui: &mut Ui, rect: Rect, key: &str, add: impl FnOnce(&mut Ui) -> R) -> (R, f32) {
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(key).max_rect(rect));
    child.set_clip_rect(rect.expand2(vec2(4.0, 0.0)).intersect(ui.clip_rect()));
    let out = egui::ScrollArea::vertical()
        .id_salt(key)
        .auto_shrink(false)
        .show(&mut child, |ui| {
            ui.set_max_width((ui.available_width() - 12.0).max(0.0));
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let r = add(ui);
            ui.add_space(24.0);
            r
        });
    (out.inner, out.state.clamped_offset().y)
}

/// The title, whose it is, and the description. `next`: what's up next after them.
fn about_video(app: &mut App, ui: &mut Ui, next: bool) -> Option<Pick> {
    let v = app.current()?.clone();
    let w = ui.available_width();
    ui.add_space(8.0);
    let title = widgets::galley_wrapped_based(ui, &v.title, theme::bold(20.0), theme::text(), w, 2, None);
    let (r, _) = ui.allocate_exact_size(vec2(w, title.size().y), Sense::hover());
    ui.painter().galley(r.min, title, theme::text());
    ui.add_space(12.0);

    let mut pick = None;
    let known = match &app.details {
        Some(Ok(d)) => Some(d.clone()),
        _ => None,
    };
    let (row, _) = ui.allocate_exact_size(vec2(w, 44.0), Sense::hover());
    let id = known.as_ref().map(|d| d.channel.id.clone()).filter(|id| !id.is_empty()).or(v.channel_id.clone());
    let pic = Rect::from_min_size(row.min + vec2(0.0, 2.0), Vec2::splat(40.0));
    videos::avatar(ui, pic, known.as_ref().and_then(|d| d.channel.avatar.as_deref()));
    let whose = known.as_ref().map(|d| d.channel.clone()).filter(|c| !c.id.is_empty()).or_else(|| Some(crate::browse::Channel { id: v.channel_id.clone()?, name: v.channel.clone(), ..Default::default() }));
    let buttons = buttons(app, ui, row, &v, known.as_ref().map_or("", |d| d.likes.as_str()), whose.as_ref());
    let (x, tw) = (pic.right() + 12.0, (w - 52.0 - buttons).max(40.0));
    let subs = known.as_ref().map_or("", |d| d.channel.meta.as_str());
    let whose = Rect::from_min_size(row.min, vec2(52.0 + widgets::galley(ui, &v.channel, theme::semibold(15.0), theme::text(), tw).size().x, 44.0));
    let resp = ui.interact(whose, ui.scope_id().with("whose"), if id.is_some() { Sense::click() } else { Sense::hover() });
    let resp = if id.is_some() { widgets::named(resp, &v.channel).on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
    widgets::text_at(ui, pos2(x, row.top() + if subs.is_empty() { 12.0 } else { 3.0 }), &v.channel, theme::semibold(15.0), theme::text(), tw);
    widgets::text_at(ui, pos2(x, row.top() + 23.0), subs, theme::regular(13.0), theme::text_dim(), tw);
    if resp.clicked() {
        pick = id.map(Pick::Channel);
    }
    ui.add_space(14.0);

    match app.details.clone() {
        None => {
            ui.vertical_centered(widgets::loader);
        }
        Some(Err(why)) => {
            ui.label(RichText::new(why).font(theme::regular(13.5)).color(theme::text_dim()));
            ui.add_space(8.0);
            if widgets::pill(ui, crate::tr!("ui-try-again"), None, false).clicked() {
                app.ask_details(&v.id);
            }
        }
        Some(Ok(d)) => {
            egui::Frame::new().fill(theme::glass(0.06)).corner_radius(theme::corner(12.0)).inner_margin(egui::Margin::same(14)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                let said: Vec<&str> = [d.views.as_str(), d.date.as_str()].into_iter().filter(|s| !s.is_empty()).collect();
                if !said.is_empty() {
                    ui.label(RichText::new(said.join(" · ")).font(theme::semibold(13.5)).color(theme::text()));
                    ui.add_space(6.0);
                }
                let long = d.description.iter().map(|(t, _)| t.chars().count()).sum::<usize>() > BRIEF || d.description.iter().map(|(t, _)| t.matches('\n').count()).sum::<usize>() > 4;
                let shown = if long && !app.description_open { brief(&d.description, BRIEF, 3) } else { d.description };
                if let Some(to) = linked(ui, &shown, theme::text_dim(), app.accent_color()) {
                    pick = follow_link(app, ui, to).or(pick.take());
                }
                if long {
                    ui.add_space(8.0);
                    let label = if app.description_open { crate::tr!("video-less") } else { crate::tr!("video-more") };
                    let more = ui.add(egui::Label::new(RichText::new(label).font(theme::semibold(13.5)).color(theme::text())).sense(Sense::click()).selectable(false));
                    if more.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        app.description_open = !app.description_open;
                    }
                }
            });
        }
    }
    ui.add_space(22.0);
    pick = comments::section(app, ui, next).or(pick);
    if next {
        ui.add_space(22.0);
        pick = up_next(app, ui).or(pick);
    }
    pick
}

/// At the right of `row`: follow the channel, like the video, and put it in a playlist. How
/// much room they take.
fn buttons(app: &mut App, ui: &mut Ui, row: Rect, v: &crate::model::Video, likes: &str, whose: Option<&crate::browse::Channel>) -> f32 {
    use super::yours::{Chip, chip, chip_w, follow_chip};
    let (small, gap) = (row.width() < 830.0, 8.0);
    let mut at = row.right_center();
    let more = chip(ui, at, Some(icon::MORE), "", crate::tr!("more"), Chip::Plain);
    widgets::menu_popup(&more).show(|ui| controls::video_menu(app, ui));
    at.x -= chip_w(ui, Some(icon::MORE), "") + gap;
    let label = if small { "" } else { crate::tr!("share") };
    let share = chip(ui, at, Some(icon::SHARE), label, crate::tr!("share"), Chip::Plain);
    widgets::menu_popup(&share).show(|ui| {
        widgets::menu_body(ui, 220.0);
        let now = app.shown_position();
        controls::share_menu(app, ui, v, now);
    });
    at.x -= chip_w(ui, Some(icon::SHARE), label) + gap;
    if !v.live {
        let label = if small { "" } else { crate::tr!("download") };
        if chip(ui, at, Some(icon::DOWNLOAD), label, crate::tr!("download"), Chip::Plain).clicked() {
            app.ask_download(v.clone());
        }
        at.x -= chip_w(ui, Some(icon::DOWNLOAD), label) + gap;
    }
    let label = if small { "" } else { crate::tr!("save") };
    if chip(ui, at, Some(icon::LIST_PLUS), label, crate::tr!("save-to"), Chip::Plain).clicked() {
        app.dialog = Some(super::dialogs::Dialog::Save(v.clone(), String::new()));
    }
    at.x -= chip_w(ui, Some(icon::LIST_PLUS), label) + gap;
    let on = app.library.likes(&v.id);
    let name = if on { crate::tr!("like-undo") } else { crate::tr!("like") };
    if chip(ui, at, Some(icon::THUMBS_UP), likes, name, if on { Chip::On } else { Chip::Plain }).clicked() {
        app.toggle_like(v);
    }
    at.x -= chip_w(ui, Some(icon::THUMBS_UP), likes) + gap;
    if let Some(c) = whose {
        at.x -= follow_chip(app, ui, at, c, small) + gap;
    }
    row.right() - at.x + 8.0
}

/// Goes where a link in a description or a comment does.
pub(super) fn follow_link(app: &mut App, ui: &Ui, to: Goes) -> Option<Pick> {
    match to {
        Goes::Time(at) => app.actions.push(Action::Seek(at)),
        Goes::Video(id) => return Some(Pick::Play(crate::model::Video { thumbs: crate::browse::thumbs(&id), id, ..Default::default() })),
        Goes::Channel(id) => return Some(Pick::Channel(id)),
        Goes::Web(url) => ui.ctx().open_url(egui::OpenUrl::new_tab(url)),
    }
    None
}

/// The start of a description or a comment, `most` characters and line breaks at most, cut
/// between its pieces or in a plain one.
pub(super) fn brief(all: &[crate::browse::Piece], most: usize, breaks: usize) -> Vec<crate::browse::Piece> {
    let (mut chars, mut lines, mut out) = (0, 0, Vec::new());
    for (text, to) in all {
        let mut kept = String::new();
        for c in text.chars() {
            lines += usize::from(c == '\n');
            if chars >= most || lines > breaks {
                break;
            }
            kept.push(c);
            chars += 1;
        }
        let cut = kept.len() < text.len();
        // Half a link says something else than all of it.
        if !cut || to.is_none() {
            out.push((kept, to.clone()));
        }
        if cut {
            out.push(("…".into(), None));
            break;
        }
    }
    out
}

/// Text in `color`, its links in `accent`: where the one clicked goes.
pub(super) fn linked(ui: &mut Ui, pieces: &[crate::browse::Piece], color: Color32, accent: Color32) -> Option<Goes> {
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = ui.available_width();
    // Where each link is, in characters.
    let (mut at, mut links) = (0, Vec::new());
    for (text, to) in pieces {
        let color = if to.is_some() { accent } else { color };
        job.append(text, 0.0, egui::TextFormat { font_id: theme::regular(13.5), color, line_height: Some(20.0), ..Default::default() });
        let end = at + text.chars().count();
        if let Some(to) = to {
            links.push((at..end, to));
        }
        at = end;
    }
    let g = ui.fonts_mut(|f| f.layout_job(job));
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), g.size().y), Sense::click());
    ui.painter().galley(rect.min, g.clone(), color);
    let p = resp.hover_pos()? - rect.min;
    // Past a line's end is no link's, though its last letter is the nearest.
    let row = g.rows.iter().find(|r| r.rect().y_range().contains(p.y))?;
    if !row.rect().x_range().contains(p.x) {
        return None;
    }
    let letter = g.cursor_from_pos(p - vec2(3.0, 0.0)).index.0;
    let to = links.into_iter().find(|(r, _)| r.contains(&letter))?.1.clone();
    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    resp.clicked().then_some(to)
}

/// The queue, then what YouTube relates to the video.
fn up_next(app: &mut App, ui: &mut Ui) -> Option<Pick> {
    let mut pick = None;
    if !app.queue.is_empty() {
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
        widgets::text_at(ui, head.min, crate::tr!("queue"), theme::bold(17.0), theme::text(), head.width() - 60.0);
        let g = ui.painter().layout_no_wrap(crate::tr!("queue-clear").to_owned(), theme::regular(13.0), theme::text_dim());
        let r = Rect::from_min_size(pos2(head.right() - g.size().x, head.top() + 3.0), g.size());
        let clear = widgets::named(ui.interact(r, ui.scope_id().with("queue-clear"), Sense::click()), crate::tr!("queue-clear")).on_hover_cursor(egui::CursorIcon::PointingHand);
        let c = if clear.hovered() { theme::text() } else { theme::text_dim() };
        ui.painter().galley_with_override_text_color(r.min, g, c);
        ui.add_space(12.0);
        let mut gone = None;
        for (i, v) in app.queue.iter().enumerate() {
            let (p, x) = ui.push_id(("queued", &v.id), |ui| videos::queued(ui, v)).inner;
            pick = p.or(pick);
            if x {
                gone = Some(i);
            }
            ui.add_space(12.0);
        }
        if let Some(i) = gone {
            app.queue.remove(i);
        }
        if clear.clicked() {
            app.queue.clear();
        }
        ui.add_space(10.0);
    }
    pick = super::mix::list(app, ui).or(pick);
    let Some(Ok(d)) = &app.details else { return pick };
    if d.related.is_empty() {
        return pick;
    }
    ui.label(RichText::new(crate::tr!("video-related")).font(theme::bold(17.0)).color(theme::text()));
    ui.add_space(12.0);
    for v in &d.related {
        pick = ui.push_id((&v.id, &v.mix), |ui| videos::row(ui, v)).inner.or(pick);
        ui.add_space(12.0);
    }
    pick
}

/// The thumbnail's blurred colours, dark, over a colour of its own: the pages never show
/// through.
fn backdrop(app: &App, ui: &Ui, screen: Rect, sheet: Rect) {
    let p = ui.painter().with_clip_rect(sheet.intersect(screen));
    p.rect_filled(sheet, 0.0, if app.fullscreen { Color32::BLACK } else { app.look().solid() });
    if app.fullscreen || app.flat_bg || app.shorts.on {
        return;
    }
    if let Some(bg) = &app.bg {
        let b = &app.look().background;
        bg.paint(&p, screen, Params { time: app.bg_time as f32, blend: app.art_blend, intensity: b.intensity, saturation: b.saturation, dim: 0.32, dim_prev: 0.32, scale: b.scale, contrast: 1.0, dither: b.dither, rotate: 0.0, alpha: 1.0 });
    }
}

/// Between the window's buttons and the app's mark, beside the few points that are there anyway.
const MARK_GAP: f32 = 18.0;

/// The app's mark, which brings the sidebar.
pub(super) fn header(app: &mut App, ui: &mut Ui, sheet: Rect) {
    let row = Rect::from_min_size(sheet.min, vec2(sheet.width(), titlebar::HEIGHT));
    titlebar::drag_area(ui, row, "watch");
    let past = titlebar::left_gap(ui.ctx(), row.shrink2(vec2(18.0, 0.0)), 0.0);
    // Well clear of the window's own buttons, not one more in their row.
    let x = row.left() + 18.0 + past + if past > 0.0 { MARK_GAP } else { 0.0 };
    mark(app, ui, pos2(x + 13.0, row.center().y), 26.0);
}

/// The app's mark at `c`: pointed at, the sidebar slides in, as at the window's edge; a click
/// keeps it there.
fn mark(app: &mut App, ui: &mut Ui, c: egui::Pos2, d: f32) {
    let hit = Rect::from_center_size(c, Vec2::splat(d + 14.0));
    let resp = widgets::named(ui.interact(hit, ui.scope_id().with("mark"), Sense::click()), crate::tr!("sidebar-key")).on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
    super::pages::icon_at(ui, crate::appicon::get(app.app_icon), Rect::from_center_size(c, Vec2::splat(d * (1.0 + 0.08 * h))));
    widgets::focus_ring(ui, &resp, hit, 10.0);
    app.drawer.at_mark = resp.hovered();
    if resp.clicked() {
        app.drawer.toggle();
    }
}

/// Over the picture in full screen: the app's mark, and what plays.
fn full_header(app: &mut App, ui: &mut Ui, picture: Rect) {
    let t = app.over_t;
    if t <= 0.0 {
        return;
    }
    super::shell::smooth_vgradient(ui.painter(), picture.with_max_y(picture.top() + 120.0), Color32::from_black_alpha((190.0 * t) as u8), Color32::TRANSPARENT);
    let mut ui = ui.new_child(egui::UiBuilder::new().id_salt("full-top").max_rect(picture));
    ui.multiply_opacity(t);
    mark(app, &mut ui, picture.min + vec2(38.0, 37.0), 32.0);
    let Some(v) = app.current() else { return };
    let (x, w) = (picture.left() + 66.0, picture.width() - 100.0);
    widgets::text_at(&ui, pos2(x, picture.top() + 15.0), &v.title, theme::semibold(18.0), Color32::WHITE, w);
    widgets::text_at(&ui, pos2(x, picture.top() + 40.0), &v.channel, theme::regular(13.5), Color32::from_white_alpha(200), w);
}

/// The picture and what's on it: a click plays or pauses, two go full screen.
fn stage(app: &mut App, ui: &mut Ui, at: Rect, np: f32, now: f64) {
    let resp = ui.interact(at, ui.scope_id().with("stage"), Sense::click());
    // An open menu's: the click that closes it does nothing else.
    let (open, id) = (egui::Popup::is_any_open(ui.ctx()), ui.scope_id().with("menu-was"));
    let menu = ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or_default::<bool>(id), open));
    let held = app.hold_for_speed(ui, &resp);
    app.gestures.stage = Some(at);
    widgets::right_click_menu(&resp).show(|ui| controls::video_menu(app, ui));
    if resp.double_clicked() {
        // Its first click already played or paused: put that back.
        app.toggle();
        app.flashed = None;
        app.set_fullscreen(ui.ctx(), !app.fullscreen);
    } else if resp.clicked() && !held && !menu && app.video_error.is_none() {
        app.flash(if app.playing() || app.buffering() { Flash::Pause } else { Flash::Play });
        app.toggle();
    }
    let radius = if app.fullscreen || app.wider { 0.0 } else { theme::thumb_radius() * 1.5 };
    picture(app, ui, at, radius, np >= 1.0, now);
    if app.wider && !app.fullscreen && under() {
        app.glow_melt(ui.painter(), at);
        // The controls' shade runs on under it, or it would end in a line.
        let dark = Color32::from_black_alpha((f32::from(controls::SHADE) * app.over_t) as u8);
        let below = Rect::from_min_size(at.left_bottom(), vec2(at.width(), 150.0));
        super::shell::smooth_vgradient(&ui.ctx().layer_painter(layer()), below, dark, Color32::TRANSPARENT);
    }
    if np >= 1.0 {
        app.over_t = controls::over(app, ui, at, radius, now);
        if app.fullscreen && under() {
            full_header(app, ui, at);
        }
        if app.gestures.held.is_some() {
            controls::label(ui, at, &controls::speed_name(super::gestures::HELD_SPEED), 1.0);
        }
    }
}

/// The video in `picture`: the player's view once it can show, the thumbnail until then.
/// `still`: nothing here is moving.
pub(super) fn picture(app: &mut App, ui: &mut Ui, picture: Rect, radius: f32, still: bool, now: f64) {
    let shows = (under() || still) && app.video_error.is_none() && app.player.picture().is_some() && !covered(app, ui.ctx());
    let zoom = f64::from(ui.ctx().zoom_factor());
    app.player.show_at(shows.then(|| [picture.left(), picture.top(), picture.width(), picture.height()].map(|v| f64::from(v) * zoom)));
    if shows && under() {
        shader::cut(ui.painter(), picture, radius);
        waiting(app, ui, picture, radius, now);
        return;
    }
    if shows && cfg!(target_os = "macos") {
        return;
    }
    ui.painter().rect_filled(picture, radius, Color32::BLACK);
    if let Some(v) = app.video.as_ref().filter(|v| v.short) {
        super::shorts::cover(ui, super::shorts::upright(picture), &v.id, radius);
    } else if let Some(v) = app.video.as_ref().filter(|v| !v.thumbs.is_empty()) {
        widgets::paint_thumb(ui, fitted(picture), &v.thumbs, radius, (picture.width() * ui.ctx().pixels_per_point()) as u32);
    }
    if let Some(why) = &app.video_error {
        ui.painter().rect_filled(picture, radius, theme::shade(0.75));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_center_size(picture.center(), vec2((picture.width() - 48.0).max(120.0), 120.0))).layout(egui::Layout::top_down(egui::Align::Center)));
        child.label(egui::RichText::new(crate::tr!("video-failed")).font(theme::semibold(17.0)).color(Color32::WHITE));
        child.add_space(6.0);
        child.label(egui::RichText::new(why).font(theme::regular(13.5)).color(Color32::from_white_alpha(190)));
        child.add_space(14.0);
        if widgets::pill(&mut child, crate::tr!("ui-try-again"), None, false).clicked()
            && let Some(v) = app.video.clone()
        {
            app.play(v, None);
        }
    } else {
        waiting(app, ui, picture, radius, now);
    }
}

/// A turning arc over the picture while it waits for the network.
pub(super) fn waiting(app: &App, ui: &Ui, picture: Rect, radius: f32, now: f64) {
    if !app.buffering() {
        return;
    }
    ui.painter().rect_filled(picture, radius, theme::shade(0.45));
    let turn = now as f32 * 5.0;
    let arc = (0..24).map(|i| picture.center() + Vec2::angled(turn + i as f32 * 0.2) * 20.0).collect();
    ui.painter().add(egui::Shape::line(arc, egui::Stroke::new(3.0, Color32::WHITE)));
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_description_is_cut_short_but_never_in_a_link() {
        let link = Some(Goes::Time(1.0));
        let long = "x".repeat(BRIEF - 5);
        assert_eq!(brief(&[(long.clone(), None), ("https://example.com".into(), link.clone())], BRIEF, 3), vec![(long.clone(), None), ("…".into(), None)]);
        assert_eq!(brief(&[("a\nb\nc\nd\ne".into(), None)], BRIEF, 3), vec![("a\nb\nc\nd".into(), None), ("…".into(), None)]);
        assert_eq!(brief(&[("0:01".into(), link.clone())], BRIEF, 3), vec![("0:01".into(), link)]);
    }

    #[test]
    fn whats_next_is_beside_a_wide_picture_and_neither_overlaps() {
        for (w, beside) in [(700.0, false), (1000.0, true), (2400.0, true)] {
            let room = Rect::from_min_size(pos2(28.0, 56.0), vec2(w - 56.0, 600.0));
            let (left, next) = columns(room);
            assert_eq!(next.is_some(), beside, "{w}");
            assert!(next.is_none_or(|n| n.left() > left.right() && n.right() <= room.right()));
            let picture = top_of(left);
            assert!(left.expand(0.01).contains_rect(picture) && picture.top() == left.top() && picture.bottom() <= left.bottom() - FOOT + 0.01);
        }
    }

    #[test]
    fn the_wide_picture_leaves_the_title_in_sight() {
        for (w, h) in [(760.0, 480.0), (1440.0, 860.0), (3000.0, 900.0)] {
            let room = Rect::from_min_size(pos2(0.0, 0.0), vec2(w, h));
            for shape in [0.56, 1.33, 1.78, 2.4, 9.0] {
                let tall = wide_height(room, shape);
                assert!((120.0..=h - WIDE_FOOT).contains(&tall), "{w}x{h} {shape}: {tall}");
            }
            assert!(wide_height(room, 2.4) <= wide_height(room, 1.78));
        }
    }

    #[test]
    fn the_picture_keeps_its_shape_and_its_room() {
        for size in [vec2(1600.0, 500.0), vec2(400.0, 900.0), vec2(160.0, 90.0)] {
            let room = Rect::from_min_size(pos2(28.0, 56.0), size);
            let r = fitted(room);
            assert!((r.width() / r.height() - 16.0 / 9.0).abs() < 0.001, "{size:?}");
            assert!(room.expand(0.01).contains_rect(r), "{size:?}");
        }
        assert_eq!(fitted(Rect::from_min_size(pos2(0.0, 0.0), vec2(-20.0, 10.0))).width(), 0.0);
    }
}

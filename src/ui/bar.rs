//! The player bar: the seek line, the video's thumbnail and title, the transport and the
//! volume, laid out and coloured as the theme has them.

use egui::{Align2, Color32, Rect, Sense, Ui, Vec2, pos2, vec2};

use super::shell::{hgradient, vgradient};
use super::widgets::{self, icon_at, icon_button, named};
use super::{Action, App, fmt_time};
use crate::theme::{self, icon};

/// How far above a line along the bar's top edge it can still be grabbed.
const SEEK_LIP: f32 = 6.0;
/// The least the title gets before the buttons right of it make way.
const MIN_TITLE_W: f32 = 80.0;
/// From one of the right-hand buttons to the next.
const BUTTON: f32 = 40.0;
/// How far the skip buttons are from Play.
const SKIP_DX: f32 = 56.0;
/// From them to the video before and the next, and the least room those want.
const TURN_DX: f32 = 44.0;
const TURNS_FROM: f32 = 560.0;

/// Half the transport as it's drawn, spread and scaled as the theme has it (`look`).
fn transport_half(look: [f32; 2], turns: bool) -> f32 {
    SKIP_DX * look[0] + if turns { TURN_DX } else { 0.0 } + (22.0 * look[1] + 16.0) / 2.0
}

/// What fits beside the transport. A narrow window gives way in steps so nothing overlaps:
/// the volume slider folds into its icon (hover to show it), then the time goes (the progress
/// line still shows it on hover), then the mini player's button (Ctrl+M).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Fit {
    slider: bool,
    time: bool,
    mini: bool,
    /// How wide all of it right of the transport is.
    right: f32,
}

impl Fit {
    fn of(row_w: f32, thumb_w: f32, time_w: f32, half: f32, hide_slider: bool, video: bool) -> Self {
        let at = |slider: bool, time: bool, mini: bool| {
            let buttons = BUTTON * (2.0 * f32::from(u8::from(video)) + f32::from(u8::from(mini)));
            Self { slider, time, mini, right: buttons + if slider { 134.0 } else { 36.0 } + if time { time_w + 10.0 } else { 0.0 } }
        };
        let left = if video { thumb_w + 14.0 + MIN_TITLE_W + 16.0 } else { 0.0 };
        let steps = [at(!hide_slider, true, true), at(false, true, true), at(false, false, true)];
        steps.into_iter().find(|f| left + 2.0 * half + 12.0 + f.right <= row_w).unwrap_or(at(false, false, false))
    }

    /// The transport's middle: the bar's, or off it to keep clear of what's right of it.
    fn transport_x(&self, row: Rect, half: f32, shift: f32) -> f32 {
        (row.center().x + shift).min(row.right() - self.right - 12.0 - half).max(row.left() + half)
    }
}

pub fn player_bar(app: &mut App, ui: &mut Ui, now: f64) {
    let full = ui.max_rect();
    // A click on the bar's empty space opens the video, or goes back to the pages.
    // Registered first, so everything on the bar keeps its own clicks.
    let bar_space = ui.interact(full, ui.scope_id().with("bar-np"), Sense::click());
    if bar_space.clicked() {
        app.actions.push(Action::Watch(!app.watching));
    }
    // A floating bar is rounded: keep the progress line clear of its corners.
    let look = app.look();
    let inset = if look.chrome.player_bar == crate::preset::PlayerBar::Floating { look.chrome.bar_radius.min(full.height() / 2.0) } else { 0.0 };
    let inset = inset.max(look.chrome.progress_inset);
    let track_rect = full.shrink2(vec2(inset, 0.0));
    let (progress_px, progress_r, progress_thumb) = (look.chrome.progress_px, look.chrome.progress_radius, look.chrome.progress_thumb);
    let at_bottom = look.chrome.progress_at == crate::preset::ProgressAt::Bottom;
    let progress_color = crate::preset::paint(&look.chrome.progress_color, app.accent_color());
    let progress_color = if look.chrome.progress_color == "white" { theme::text() } else { progress_color };
    // A fill meant for a dark bar has to show on a light one: at least 3:1 on its track.
    let progress_track = theme::over(theme::glass(look.chrome.progress_track), theme::bg());
    let readable = |c: Color32| if theme::light() { theme::deepen(c, progress_track, 3.0) } else { c };
    let progress_color = theme::with_alpha(readable(progress_color), look.chrome.progress_alpha);
    let chrome = &look.chrome;
    if chrome.bar_tint.len() >= 2 && chrome.bar_tint_alpha > 0.0 && !theme::light() {
        let stops = chrome.bar_tint.len();
        for i in 0..stops - 1 {
            let at = |k: usize| theme::with_alpha(crate::preset::paint(&chrome.bar_tint[k], app.accent_color()), chrome.bar_tint_alpha);
            let seg = Rect::from_min_max(pos2(egui::lerp(full.x_range(), i as f32 / (stops - 1) as f32), full.top()), pos2(egui::lerp(full.x_range(), (i + 1) as f32 / (stops - 1) as f32), full.bottom()));
            hgradient(ui.painter(), seg, at(i), at(i + 1));
        }
    }
    if chrome.player_bar != crate::preset::PlayerBar::Floating {
        if chrome.bar_edge_top && chrome.bar_border_alpha.is_some() && (chrome.bar_np_border || !app.watching) {
            let a = chrome.bar_border_alpha.unwrap_or(0.1);
            let c = crate::preset::colour(&chrome.bar_edge_color).map_or(theme::glass(a), |c| theme::with_alpha(c, a));
            ui.painter().hline(full.x_range(), full.top() + 0.5, egui::Stroke::new(1.0, c));
        }
        if let Some([px, a]) = chrome.bar_docked_shadow.filter(|_| !app.watching) {
            let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Middle, egui::Id::unique("bar-shadow")));
            vgradient(&p, Rect::from_min_max(pos2(full.left(), full.top() - px), pos2(full.right(), full.top())), Color32::TRANSPARENT, theme::shade(a));
        }
    }
    let video = app.current().cloned();
    let playing = app.playing();
    let total = app.length();
    let pos = app.shown_position();

    // The thumbnail showing through the bar while the video is closed, under the progress line.
    // Its blurred colours: the picture itself, stretched across a thin bar, is an unreadable crop.
    if chrome.bar_cover_alpha > 0.0
        && !app.watching
        && video.is_some()
        && let Some(bg) = app.bg.as_ref()
    {
        let b = &look.background;
        let screen = ui.ctx().content_rect();
        bg.paint(&ui.painter().with_clip_rect(full), screen, crate::shader::Params { time: 0.0, blend: app.art_blend, intensity: 0.0, saturation: b.saturation, dim: chrome.bar_cover_alpha, dim_prev: chrome.bar_cover_alpha, scale: b.scale, contrast: 1.0, dither: b.dither, rotate: 0.0, alpha: 1.0 });
    }

    // Progress line along the top edge; thickens with a knob on hover.
    let above = look.chrome.progress_at == crate::preset::ProgressAt::AboveTransport;
    // Over the transport, as wide as a third of the bar.
    let track_rect = if above { Rect::from_center_size(pos2(full.center().x + look.chrome.transport_shift + look.chrome.transport_shift_frac * full.width(), track_rect.center().y), vec2(look.chrome.progress_width_frac.map_or((full.width() * 0.34).clamp(220.0, 520.0), |f| (full.width() * f).max(160.0)), track_rect.height())) } else { track_rect };
    // The time sits over the line, the line coming down to make room.
    let time_over = above && look.chrome.time_at == crate::preset::TimeAt::AboveProgress;
    let edge_y = if time_over { track_rect.top() + 24.0 } else if above { track_rect.top() + 7.0 } else if at_bottom { track_rect.bottom() - progress_px } else { track_rect.top() };
    // The bar's clip would cut a target centred on a line along its edge: those grow inward.
    let bar_hit = if above {
        Rect::from_min_size(pos2(track_rect.left(), edge_y - 6.0), vec2(track_rect.width(), 14.0))
    } else if at_bottom {
        Rect::from_min_max(pos2(track_rect.left(), full.bottom() - 14.0), pos2(track_rect.right(), full.bottom()))
    } else {
        Rect::from_min_size(pos2(track_rect.left(), edge_y), vec2(track_rect.width(), 14.0))
    };
    let resp = ui.interact(bar_hit, ui.scope_id().with("progress"), Sense::click_and_drag());
    let resp = if total > 0.0 { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
    resp.widget_info(|| egui::WidgetInfo::slider(total > 0.0, pos as f64, crate::tr!("ui-seek")));
    // A line along the bar's top edge can be grabbed from a little above it too, over the
    // page: aimed at, a thin line is easy to miss on that side. Its own target.
    // It isn't kept on screen: egui would move the area up to fit its first guess at a size,
    // and it would go on covering the page that far above (see `widgets::pointer_on`).
    let lip = Rect::from_min_max(pos2(track_rect.left(), edge_y - SEEK_LIP), pos2(track_rect.right(), edge_y));
    let lip_resp = (!above && !at_bottom && total > 0.0).then(|| {
        let area = egui::Area::new(ui.scope_id().with("seek-lip-hit")).order(egui::Order::Middle).constrain(false).fixed_pos(lip.min).show(ui.ctx(), |ui| ui.allocate_rect(lip, Sense::click_and_drag()));
        // Kept above the video's view, or it would take the press: the bar has a layer of its
        // own over it then, kept above the sheet.
        if ui.layer_id().order == egui::Order::Middle {
            ui.ctx().set_sublayer(super::watch::layer(), area.response.layer_id);
        }
        area.inner.on_hover_cursor(egui::CursorIcon::PointingHand)
    });
    // The targets on their layers, as one.
    let any = |f: fn(&egui::Response) -> bool| f(&resp) || lip_resp.as_ref().is_some_and(f);
    let at = |f: fn(&egui::Response) -> Option<egui::Pos2>| f(&resp).or_else(|| lip_resp.as_ref().and_then(f));
    // A bar button can sit over the line's target (apple-music-v3's transport, over a line
    // along the bottom). It takes the click, but egui calls the target under it hovered too, as
    // what a drag from there would move: the time tip came up over a button. Not pointed at then.
    let covered = ui.ctx().viewport(|v| v.hits.click.is_some_and(|w| w.layer_id == resp.layer_id && w.id != resp.id));
    let pointed = [(!covered).then_some(&resp), lip_resp.as_ref()];
    // Pointed at, the wheel seeks (see `seek_wheel`).
    if !covered {
        app.seek_wheel.hover(&resp);
    }
    if let Some(l) = &lip_resp {
        app.seek_wheel.hover(l);
    }
    let h = theme::anim_bool(ui.ctx(), "progress-h", pointed.iter().flatten().any(|r| r.hovered()) || any(egui::Response::dragged), 0.15);
    let thick = progress_px + if progress_thumb { 2.0 * h } else { 0.0 };
    // Along the bottom edge it thickens upward, staying inside the bar.
    let line_y = if at_bottom { edge_y - (thick - progress_px) } else { edge_y };
    let line = Rect::from_min_size(pos2(track_rect.left(), line_y), vec2(track_rect.width(), thick));
    ui.painter().rect_filled(line, progress_r, theme::glass(chrome.progress_track));
    let frac = if total > 0.0 { pos / total } else { 0.0 };
    let filled = Rect::from_min_size(line.min, vec2(line.width() * frac, thick));
    if chrome.progress_gradient.len() >= 2 {
        // Stops along the whole bar, cut off at the position: four vertices a stop.
        let stops = chrome.progress_gradient.len();
        let at = |i: usize| readable(crate::preset::paint(&chrome.progress_gradient[i], app.accent_color()));
        for i in 0..stops - 1 {
            let (a, b) = (i as f32 / (stops - 1) as f32, (i + 1) as f32 / (stops - 1) as f32);
            if a >= frac {
                break;
            }
            let end = b.min(frac);
            let seg = Rect::from_min_max(pos2(line.left() + line.width() * a, line.top()), pos2(line.left() + line.width() * end, line.bottom()));
            hgradient(ui.painter(), seg, at(i), theme::lerp_color(at(i), at(i + 1), (end - a) / (b - a)));
        }
    } else {
        ui.painter().rect_filled(filled, progress_r, progress_color);
    }
    if h > 0.0 && total > 0.0 {
        if progress_thumb {
            // It sticks out above the bar, over the video's view (a higher layer than the bar), so
            // it goes on a layer above both and outside the bar's clip, still under menus.
            let over = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Middle, ui.scope_id().with("seek-knob")));
            let k = h;
            let knob = pos2(filled.right(), line.center().y);
            // A knob colour of the theme's own is for a dark bar: on a light one the knob is
            // white with a hairline round it, as Windows' light sliders.
            let edge = (theme::light() && crate::preset::colour(&chrome.progress_thumb_color).is_some()).then(|| egui::Stroke::new(1.0, theme::shade(0.15)));
            let knob_c = match edge {
                Some(_) => Color32::WHITE,
                None if chrome.progress_thumb_color.is_empty() => progress_color,
                None => crate::preset::paint(&chrome.progress_thumb_color, app.accent_color()),
            };
            match chrome.progress_thumb_pill {
                Some([kw, kh]) => {
                    let r = Rect::from_center_size(knob, vec2(kw, kh) * k);
                    over.rect_filled(r, kw.min(kh) / 2.0, knob_c);
                    if let Some(s) = edge {
                        over.rect_stroke(r, kw.min(kh) / 2.0, s, egui::StrokeKind::Outside);
                    }
                }
                None => {
                    over.circle_filled(knob, chrome.progress_thumb_px * k, knob_c);
                    if let Some(s) = edge {
                        over.circle_stroke(knob, chrome.progress_thumb_px * k + 0.5, s);
                    }
                }
            }
            if chrome.progress_thumb_dot {
                let dot_c = if chrome.progress_thumb_dot_color.is_empty() { theme::on_text() } else { crate::preset::paint(&chrome.progress_thumb_dot_color, app.accent_color()) };
                over.circle_filled(knob, chrome.progress_thumb_px * chrome.progress_thumb_dot_frac * k, dot_c);
            }
        }
        if let Some(p) = pointed.iter().flatten().find_map(|r| r.hover_pos()) {
            // The time tip goes over everything.
            let over = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Foreground, ui.scope_id().with("seek-over")));
            let t = ((p.x - line.left()) / line.width()).clamp(0.0, 1.0) * total;
            let tip = pos2(p.x, line.top() - 16.0);
            let tip_text = crate::preset::colour(&chrome.tip_text).unwrap_or(Color32::WHITE);
            let g = widgets::time_galley(ui, &fmt_time(t as u32), theme::semibold(12.0), tip_text);
            let bg = widgets::keep_in_window(ui, Rect::from_center_size(tip, g.size() + vec2(12.0, 6.0)));
            over.rect_filled(bg, theme::menu_radius() as f32, crate::preset::colour(&chrome.tip_fill).unwrap_or(theme::shade(0.75)));
            over.galley(bg.min + vec2(6.0, 3.0), g, tip_text);
        }
    }
    if total > 0.0
        && let Some(p) = at(egui::Response::interact_pointer_pos)
    {
        let t = ((p.x - line.left()) / line.width()).clamp(0.0, 1.0) * total;
        // Dragged with the left button: a right-click held or moved a little is the menu's.
        if any(|r| r.dragged_by(egui::PointerButton::Primary)) {
            app.seek_drag = Some(t);
        }
        if any(|r| r.drag_stopped_by(egui::PointerButton::Primary)) || any(egui::Response::clicked) {
            app.seek_drag = None;
            app.actions.push(Action::Seek(t));
        }
    }
    // A drag here whose target went away under it (the knob or the strip) ends with no drag stopped: seek to where it got to, rather than leave the
    // line there. Only this line's drag: the mini player's sets the same.
    let dragging = any(|r| r.dragged_by(egui::PointerButton::Primary));
    let was_id = ui.scope_id().with("seek-was-dragged");
    if ui.ctx().data_mut(|d| std::mem::replace(d.get_temp_mut_or_default::<bool>(was_id), dragging))
        && !dragging
        && let Some(t) = app.seek_drag.take()
    {
        app.actions.push(Action::Seek(t));
    }

    let [pad_x, pad_top] = chrome.bar_pad.unwrap_or([16.0, 6.0]);
    let row = Rect::from_min_max(pos2(full.left() + pad_x, full.top() + pad_top), pos2(full.right() - pad_x, full.bottom()));
    let cy = row.center().y;
    let time_under = chrome.time_at == crate::preset::TimeAt::UnderTransport;
    let bar_scale = chrome.icon_scale.clamp(0.75, 1.5);
    let bar_rest = chrome.icon_alpha.clamp(0.5, 1.0);

    let time_c = [theme::with_alpha(theme::text_dim(), chrome.time_alpha), theme::text()];
    let time_galley = |pos: f32, left: bool| widgets::time_galley(ui, &super::fmt_running(pos, total, left), theme::weighted(chrome.time_weight, 13.0), time_c[0]);
    let time_g = (total > 0.0).then(|| time_galley(pos, app.time_left));
    // Room for the widest it gets, all the time left from the start, so neither a click on
    // the time nor its counting down folds it away or moves it.
    let time_w = time_g.as_ref().map_or(0.0, |_| time_galley(0.0, true).size().x);
    // How the theme spreads and scales the transport's buttons.
    let spread = [chrome.transport_gap.clamp(0.7, 1.5), bar_scale * chrome.transport_scale.clamp(0.75, 1.5)];
    let shift = chrome.transport_shift + chrome.transport_shift_frac * full.width();
    let thumb_h = chrome.thumb_px.unwrap_or(full.height() - 26.0).clamp(28.0, 64.0);
    let thumb_w = thumb_h * 16.0 / 9.0;
    let hidden_vol = chrome.volume_on_hover || chrome.hide_volume;
    let turns = video.is_some() && row.width() >= TURNS_FROM;
    let fit = Fit::of(row.width(), thumb_w, time_w, transport_half(spread, turns), hidden_vol, video.is_some());
    // Stock's order in some themes: the transport on the left, the video's title after it.
    let transport_left = chrome.bar_layout == crate::preset::BarLayout::SongMiddle;
    let half = transport_half(spread, turns);
    let mid = if transport_left { row.left() + half + shift.max(0.0) } else { fit.transport_x(row, half, shift) };

    // The video: its thumbnail, title and channel. A click opens it, or closes it.
    if let Some(v) = &video {
        let left = if transport_left { mid + half + 16.0 } else { row.left() };
        let end = if transport_left { row.right() - fit.right - 16.0 } else { mid - half - 16.0 };
        let thumb = Rect::from_min_size(pos2(left, cy - thumb_h / 2.0), vec2(thumb_w, thumb_h));
        let x = thumb.right() + 14.0;
        let w = (end - x).max(10.0);
        let resp = ui.interact(Rect::from_min_max(thumb.min, pos2(x + w, thumb.bottom())), ui.scope_id().with("bar-video"), Sense::click());
        let resp = named(resp, if app.watching { crate::tr!("video-close") } else { crate::tr!("video-open") }).on_hover_cursor(egui::CursorIcon::PointingHand);
        let vh = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
        let radius = chrome.thumb_radius.unwrap_or(theme::thumb_radius() + 1.0);
        if let Some([blur, a]) = chrome.thumb_glow {
            let c = crate::preset::paint(&chrome.thumb_glow_color, app.accent_color());
            ui.painter().add(egui::epaint::Shadow { offset: [0, 0], blur: blur as u8, spread: 0, color: theme::with_alpha(c, a) }.as_shape(thumb, egui::CornerRadius::same(radius as u8)));
        }
        let px = (thumb_w * ui.ctx().pixels_per_point()) as u32;
        super::cover_fade::show(ui, "bar", v, |ui, v| widgets::paint_thumb(ui, thumb, &v.thumbs, radius, px));
        if vh > 0.0 {
            ui.painter().rect_filled(thumb, radius, theme::shade(0.45 * vh));
            icon_at(ui, thumb.center(), if app.watching { icon::CHEVRON_DOWN } else { icon::CHEVRON_UP }, 22.0, theme::with_alpha(Color32::WHITE, vh));
        }
        let title = app.video_name();
        let (_, cut) = widgets::text_at_elided(ui, pos2(x, cy - 19.0), title, theme::weighted(chrome.bar_title_weight, chrome.bar_title_px), theme::text(), w);
        widgets::text_at_elided(ui, pos2(x, cy + 2.0), &v.channel, theme::regular(chrome.bar_byline_px), theme::with_alpha(theme::text_dim(), chrome.bar_byline_alpha), w);
        let resp = if cut { resp.on_hover_text(title) } else { resp };
        if resp.clicked() {
            app.actions.push(Action::Watch(!app.watching));
        }
    }

    // The transport: 10 seconds back, play, 10 seconds on.
    let center = pos2(mid, cy) + vec2(0.0, if time_under { -9.0 } else if time_over { 12.0 } else { 0.0 });
    for back in [true, false] {
        let r = Rect::from_center_size(center + vec2(if back { -SKIP_DX } else { SKIP_DX } * spread[0], 0.0), Vec2::splat(22.0 * spread[1] + 16.0));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
        child.multiply_opacity(chrome.side_alpha.clamp(0.5, 1.0));
        if widgets::skip_button(&mut child, back, 22.0 * spread[1]).clicked() {
            app.skip(back);
        }
        if turns {
            let there = if back { app.has_previous() } else { app.upcoming().is_some() };
            let (name, glyph) = if back { (crate::tr!("video-previous"), icon::SKIP_BACK) } else { (crate::tr!("video-next-short"), icon::SKIP_FORWARD) };
            let size = 19.0 * spread[1];
            let r = Rect::from_center_size(r.center() + vec2(if back { -TURN_DX } else { TURN_DX }, 0.0), Vec2::splat(size + 16.0));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
            child.multiply_opacity(if there { chrome.side_alpha.clamp(0.5, 1.0) } else { 0.35 });
            if icon_button(&mut child, glyph, size, name, false).clicked() {
                if back { app.play_previous() } else { app.play_next() }
            }
        }
    }
    let play_size = chrome.play_scale.clamp(0.8, 1.5);
    let pr = Rect::from_center_size(center, Vec2::splat(46.0 * play_size));
    let presp = ui.interact(pr, ui.scope_id().with("play"), Sense::click());
    let presp = named(presp, if playing { crate::tr!("ui-pause") } else { crate::tr!("ui-play") }).on_hover_cursor(egui::CursorIcon::PointingHand);
    let ph = theme::anim_bool(ui.ctx(), presp.id.with("h"), presp.hovered(), 0.15);
    let controls = &app.look().app.controls;
    let scale = play_size * if presp.is_pointer_button_down_on() { 0.92 } else { 1.0 + (controls.play_hover_scale - 1.0) * ph };
    use crate::preset::PlayButton;
    let kind = if app.look().app.accent_controls || app.accent_controls { PlayButton::Accent } else { app.look().chrome.play_button };
    let glyph = match kind {
        PlayButton::Disc => {
            let rest = if theme::light() { theme::text() } else { Color32::WHITE };
            ui.painter().circle_filled(center, 23.0 * scale, rest);
            theme::on_text()
        }
        PlayButton::Bare => {
            ui.painter().circle_filled(center, 23.0 * scale, theme::glass(0.1 * ph));
            theme::text()
        }
        PlayButton::Ghost => {
            ui.painter().circle_filled(center, 23.0 * scale, theme::glass(0.1 + 0.05 * ph));
            ui.painter().circle_stroke(center, 23.0 * scale, egui::Stroke::new(1.0, theme::glass(0.2)));
            theme::text()
        }
        PlayButton::Accent => {
            let a = app.accent_color();
            ui.painter().circle_filled(center, 23.0 * scale, a);
            theme::on_fill(a)
        }
    };
    let buffering = app.buffering();
    let morph = theme::anim_bool(ui.ctx(), "play-morph", playing || buffering, 0.18);
    if buffering {
        let a = now as f32 * 6.0;
        ui.painter().add(egui::Shape::Path(egui::epaint::PathShape::line(
            (0..20).map(|i| {
                let t = a + i as f32 * 0.22;
                center + vec2(t.cos(), t.sin()) * 9.0
            })
            .collect(),
            egui::epaint::PathStroke::new(2.5, glyph),
        )));
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
    } else if morph > 0.5 {
        widgets::pause_bars(ui, center, 8.0 * (2.0 * morph - 1.0).max(0.4), glyph);
    } else {
        widgets::play_triangle(ui, center, 8.5 * (1.0 - 2.0 * morph).max(0.4), glyph);
    }
    if presp.clicked() {
        app.toggle();
    }
    if time_under
        && let Some(g) = time_g.clone()
    {
        let at = pos2(center.x - g.size().x / 2.0, center.y + 21.0);
        // As wide as the wider of the two, so a second click lands on it too; clear of Play above.
        let hit = Rect::from_x_y_ranges(center.x - time_w / 2.0..=center.x + time_w / 2.0, at.y.max(pr.bottom())..=at.y + g.size().y);
        widgets::time_toggle(ui, hit, at, g, time_c, &mut app.time_left);
    }
    if time_over
        && let Some(g) = time_g.clone()
    {
        let at = pos2(line.center().x - g.size().x / 2.0, edge_y - g.size().y - 3.0);
        // Clear of the progress line's target below, which a press there drags.
        let hit = Rect::from_x_y_ranges(line.center().x - time_w / 2.0..=line.center().x + time_w / 2.0, at.y..=(at.y + g.size().y).min(bar_hit.top()));
        widgets::time_toggle(ui, hit, at, g, time_c, &mut app.time_left);
    }

    // Right to left: the video's view, full screen while it's up, the mini player, then the
    // volume and the time.
    let mut rx = row.right();
    let size = 18.0 * bar_scale;
    let mut right_btn = |ui: &mut Ui, glyph: char, name: &str| {
        // No wider than the step to the next, so a big icon doesn't take the next one's clicks.
        let r = Rect::from_center_size(pos2(rx - 18.0, cy), vec2((size + 16.0).min(BUTTON), size + 16.0));
        rx -= BUTTON;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
        child.multiply_opacity(bar_rest);
        icon_button(&mut child, glyph, size, name, false)
    };
    if video.is_some() {
        let more = right_btn(ui, icon::MORE, crate::tr!("more"));
        widgets::menu_popup(&more).align(egui::RectAlign::TOP_END).show(|ui| super::controls::video_menu(app, ui));
        // A right click on the bar's empty space says the same.
        widgets::right_click_menu(&bar_space).show(|ui| super::controls::video_menu(app, ui));
    }
    if video.is_some() && right_btn(ui, if app.watching { icon::CHEVRON_DOWN } else { icon::CHEVRON_UP }, if app.watching { crate::tr!("video-close") } else { crate::tr!("video-open") }).clicked() {
        app.actions.push(Action::Watch(!app.watching));
    }
    if fit.mini && right_btn(ui, icon::PICTURE_IN_PICTURE, crate::tr!("ui-mini-shortcut")).clicked() {
        app.actions.push(Action::Mini(true));
    }
    let compact_vol = !fit.slider;
    // Volume: a slider beside its icon, or in a narrow window the icon alone with the
    // slider in a small popup above it while the pointer is over either. A theme that
    // hides the volume hides only the slider in the bar: the icon and its popup stay.
    let vol = app.player.volume();
    let vi = if compact_vol {
        Rect::from_center_size(pos2(rx - 16.0, cy), Vec2::splat(32.0))
    } else {
        let slider = Rect::from_min_size(pos2(rx - 96.0, cy - 10.0), vec2(90.0, 20.0));
        volume_slider(app, ui, slider, "vol");
        Rect::from_center_size(pos2(slider.left() - 18.0, cy), Vec2::splat(32.0))
    };
    let vglyph = if vol == 0.0 { icon::VOLUME_X } else if vol < 0.5 { icon::VOLUME_1 } else { icon::VOLUME_2 };
    let mresp = named(ui.interact(vi, ui.scope_id().with("mute"), Sense::click()), crate::tr!("ui-mute")).on_hover_cursor(egui::CursorIcon::PointingHand);
    icon_at(ui, vi.center(), vglyph, 18.0, if mresp.hovered() { theme::text() } else { theme::text_dim() });
    if compact_vol {
        let pop_id = ui.scope_id().with("vol-pop");
        let pop = Rect::from_center_size(pos2(vi.center().x, full.top() - 30.0), vec2(140.0, 40.0));
        // Stays open across the gap between icon and popup, and while dragging.
        let keep = ui.ctx().pointer_hover_pos().is_some_and(|p| pop.union(vi).expand(4.0).contains(p))
            || ui.input(|i| i.pointer.any_down());
        let open = mresp.hovered() || (ui.data(|d| d.get_temp::<bool>(pop_id).unwrap_or(false)) && keep);
        ui.data_mut(|d| d.insert_temp(pop_id, open));
        let a = theme::anim_bool(ui.ctx(), pop_id.with("a"), open, 0.12);
        if a > 0.0 {
            egui::Area::new(pop_id).order(egui::Order::Foreground).fixed_pos(pop.min).interactable(open).show(ui.ctx(), |ui| {
                ui.set_opacity(a);
                let (r, _) = ui.allocate_exact_size(pop.size(), Sense::hover());
                widgets::menu_panel(ui, r, theme::corner(20.0), a);
                volume_slider(app, ui, Rect::from_center_size(r.center(), vec2(r.width() - 32.0, 20.0)), "s");
            });
        }
        // Scrolling over the icon still sets the volume.
        let scroll = if mresp.hovered() { ui.input(|i| i.smooth_scroll_delta.y) } else { 0.0 };
        if scroll != 0.0 {
            app.player.set_volume((vol + scroll * app.volume_per_px()).clamp(0.0, 1.0));
        }
    }
    if mresp.clicked() {
        app.toggle_mute();
    }
    if let Some(g) = time_g.filter(|_| fit.time && !time_under && !time_over) {
        let gap = if compact_vol { 4.0 } else { 10.0 };
        let right = vi.left() - gap;
        let at = pos2(right - g.size().x, cy - g.size().y / 2.0);
        let hit = Rect::from_x_y_ranges(right - time_w..=right, at.y..=at.y + g.size().y);
        widgets::time_toggle(ui, hit, at, g, time_c, &mut app.time_left);
    }
}

/// The volume track: click or drag to set, scroll over it to nudge. Pointed at, the
/// volume shows above the knob.
pub(super) fn volume_slider(app: &mut App, ui: &mut Ui, slider: Rect, salt: &str) {
    let vol = app.player.volume();
    let vresp = ui.interact(slider, ui.scope_id().with(salt), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::PointingHand);
    vresp.widget_info(|| egui::WidgetInfo::slider(true, vol as f64, crate::tr!("ui-volume")));
    let vh = theme::anim_bool(ui.ctx(), ui.scope_id().with((salt, "h")), vresp.hovered() || vresp.dragged(), 0.15);
    let track_r = Rect::from_center_size(slider.center(), vec2(slider.width(), 4.0));
    ui.painter().rect_filled(track_r, 2.0, theme::glass(0.15));
    let fill = Rect::from_min_size(track_r.min, vec2(track_r.width() * vol, 4.0));
    let accent = app.accent_color();
    let (rest, full) = if app.look().app.accent_controls || app.accent_controls { (accent, accent) } else { (theme::text_dim(), theme::text()) };
    ui.painter().rect_filled(fill, 2.0, theme::lerp_color(rest, full, vh));
    ui.painter().circle_filled(pos2(fill.right(), track_r.center().y), 2.0 + 4.5 * vh, full);
    if let Some(p) = vresp.interact_pointer_pos()
        && (vresp.dragged() || vresp.clicked())
    {
        app.player.set_volume(((p.x - track_r.left()) / track_r.width()).clamp(0.0, 1.0));
    }
    if vresp.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll != 0.0 {
            app.player.set_volume((vol + scroll * app.volume_per_px()).clamp(0.0, 1.0));
        }
    }
    if vh > 0.0 {
        // Where the volume is now, after this frame's drag or scroll. Above everything,
        // so the player bar's popup slider doesn't cut it off.
        let now = app.player.volume();
        let at = pos2(track_r.left() + track_r.width() * now, track_r.top() - 12.0);
        let layer = egui::LayerId::new(egui::Order::Tooltip, ui.scope_id().with((salt, "pct")));
        ui.ctx().layer_painter(layer).text(at, Align2::CENTER_BOTTOM, format!("{}%", (now * 100.0).round()), theme::semibold(12.0), theme::with_alpha(theme::text(), vh));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_narrow_bar_folds_buttons_rather_than_overlap_them() {
        let half = transport_half([1.0, 1.0], false);
        let thumb = 82.0;
        let mut last = None;
        for w in (300..1600).rev().step_by(4) {
            let row = Rect::from_min_size(pos2(16.0, 0.0), vec2(w as f32, 72.0));
            let fit = Fit::of(row.width(), thumb, 90.0, half, false, true);
            let x = fit.transport_x(row, half, 0.0);
            // Never under the buttons right of it, nor past the bar's left.
            if w >= 340 {
                assert!(x + half + 11.9 <= row.right() - fit.right, "{w}: {fit:?}");
            }
            assert!(x - half >= row.left() - 0.1, "{w}: {fit:?}");
            // What's gone stays gone as it narrows on.
            if let Some(Fit { slider, time, mini, .. }) = last {
                assert!(slider || !fit.slider);
                assert!(time || !fit.time);
                assert!(mini || !fit.mini);
            }
            last = Some(fit);
        }
        assert!(Fit::of(1200.0, thumb, 90.0, half, false, true).slider);
        assert!(!Fit::of(1200.0, thumb, 90.0, half, true, true).slider, "a theme that hides the slider");
    }
}

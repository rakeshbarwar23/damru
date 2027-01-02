//! App chrome: background, sidebar, top bar, toasts.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use egui::emath::GuiRounding as _;
use egui::{Align2, Color32, Pos2, Rect, Sense, Ui, Vec2, pos2, vec2};

use super::widgets::{self, icon_at, icon_button, named};
use super::{Action, App, Page};
use crate::link;
use crate::shader::Params;
use crate::theme::{self, icon};

// ------------------------------------------------------------------ background

/// Vertical gradient (top colour → bottom colour) over `rect`.
use egui::lerp;

pub fn vgradient(painter: &egui::Painter, rect: Rect, top: Color32, bottom: Color32) {
    gradient(painter, rect, [top, top, bottom, bottom]);
}

/// `vgradient` along a smoothstep, so it has no visible start or end.
pub fn smooth_vgradient(painter: &egui::Painter, rect: Rect, top: Color32, bottom: Color32) {
    const ROWS: usize = 12;
    let mut mesh = egui::Mesh::default();
    for i in 0..=ROWS {
        let t = i as f32 / ROWS as f32;
        let c = top.lerp_to_gamma(bottom, t * t * (3.0 - 2.0 * t));
        let y = lerp(rect.top()..=rect.bottom(), t);
        mesh.colored_vertex(pos2(rect.left(), y), c);
        mesh.colored_vertex(pos2(rect.right(), y), c);
        if i > 0 {
            let at = (i * 2) as u32;
            mesh.add_triangle(at - 2, at - 1, at);
            mesh.add_triangle(at - 1, at + 1, at);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// `color` over `rect`, held down to the last `fade` points and fading out along a smoothstep
/// over those — and over `feather` points at its left and right ends — matching the frosted top
/// row's own fade.
fn fade_out_down(painter: &egui::Painter, rect: Rect, fade: f32, feather: f32, color: Color32) {
    const ROWS: usize = 12;
    const ENDS: usize = 8;
    let smooth = |t: f32| t * t * (3.0 - 2.0 * t);

    let mut xs = Vec::with_capacity(if feather > 0.0 { 2 * ENDS + 2 } else { 2 });
    if feather > 0.0 {
        let half = rect.width() * 0.5;
        let f = feather.min(half);
        for i in 0..=ENDS {
            let t = i as f32 / ENDS as f32;
            xs.push((rect.left() + f * t, smooth(t)));
        }
        let right_start = rect.right() - f;
        for i in 0..=ENDS {
            let t = i as f32 / ENDS as f32;
            if i == 0 && (right_start - (rect.left() + f)).abs() < 0.01 {
                continue;
            }
            xs.push((right_start + f * t, 1.0 - smooth(t)));
        }
    } else {
        xs.push((rect.left(), 1.0));
        xs.push((rect.right(), 1.0));
    }

    let from = (rect.bottom() - fade).max(rect.top());
    let mut ys = Vec::with_capacity(ROWS + 2);
    if from > rect.top() {
        ys.push((rect.top(), 1.0));
    }
    for i in 0..=ROWS {
        let t = i as f32 / ROWS as f32;
        ys.push((lerp(from..=rect.bottom(), t), 1.0 - smooth(t)));
    }

    let cols = xs.len() as u32;
    let mut mesh = egui::Mesh::default();
    for (iy, &(y, vy)) in ys.iter().enumerate() {
        for &(x, vx) in &xs {
            let c = Color32::TRANSPARENT.lerp_to_gamma(color, vx * vy);
            mesh.colored_vertex(pos2(x, y), c);
        }
        if iy > 0 {
            let row = iy as u32 * cols;
            let prev = row - cols;
            for ix in 0..(cols - 1) {
                mesh.add_triangle(prev + ix, prev + ix + 1, row + ix);
                mesh.add_triangle(prev + ix + 1, row + ix + 1, row + ix);
            }
        }
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// Horizontal gradient (left colour → right colour) over `rect`.
pub fn hgradient(painter: &egui::Painter, rect: Rect, left: Color32, right: Color32) {
    gradient(painter, rect, [left, right, left, right]);
}

/// Corner colours: left top, right top, left bottom, right bottom.
fn gradient(painter: &egui::Painter, rect: Rect, c: [Color32; 4]) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), c[0]);
    mesh.colored_vertex(rect.right_top(), c[1]);
    mesh.colored_vertex(rect.left_bottom(), c[2]);
    mesh.colored_vertex(rect.right_bottom(), c[3]);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    painter.add(egui::Shape::mesh(mesh));
}

/// The background mode browse pages use: the theme's own choice, else whatever now
/// playing uses.
fn page_mode(look: &crate::preset::Preset) -> crate::preset::BgMode {
    use crate::preset::{BgMode, PageBg};
    // A theme file's background is the page. A flat colour returns before this.
    if theme::file_background().is_some() {
        return BgMode::Solid;
    }
    match look.app.page_bg {
        PageBg::Same => look.background.mode,
        PageBg::Static => BgMode::CoverStatic,
        PageBg::Accent => BgMode::AccentGradient,
        PageBg::Solid => BgMode::Solid,
    }
}

/// Range and step of Settings › Appearance › Background speed and brightness, as
/// multiples of the theme's own (1: the theme's).
pub const BG_SPEED: (f32, f32, f32) = (0.25, 3.0, 0.25);
pub const BG_BRIGHTNESS: (f32, f32, f32) = (0.5, 2.0, 0.1);

/// A saved factor: the theme's own (1) unless one in range was saved, on its steps so
/// stepping can come back to exactly 100%.
pub fn load_factor(saved: Option<String>, (min, max, step): (f32, f32, f32)) -> f32 {
    let v = saved.and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(1.0);
    (((v / step).round() * step * 100.0).round() / 100.0).clamp(min, max)
}

/// Settings › Appearance › Animation speed as saved: a factor in its range, or "off" for
/// [`crate::theme::ANIM_OFF`].
pub fn load_anim_speed(saved: Option<String>) -> f32 {
    match saved.as_deref() {
        Some("off") => crate::theme::ANIM_OFF,
        _ => load_factor(saved, crate::theme::ANIM_SPEED_RANGE),
    }
}

/// The animation speed as it's saved ([`load_anim_speed`] reads it back).
pub fn save_anim_speed(v: f32) -> String {
    if v >= crate::theme::ANIM_OFF { "off".to_owned() } else { format!("{v:.2}") }
}

/// Moves the animated background's clock on by a frame. The backdrop of the video's
/// view runs on it too, also where the pages' background isn't drawn (full screen).
pub fn background_clock(app: &mut App, now: f64) {
    use crate::preset::BgMode;
    let elapsed = (now - app.last_frame).max(0.0);
    let dt = elapsed.min(0.1);
    app.last_frame = now;
    let b = &app.look().background;
    let animated = matches!(b.mode, BgMode::Kawarp | BgMode::CoverFullbleed) && b.speed > 0.0;
    if app.anim_bg && animated && app.playing() {
        app.bg_time += dt * (b.speed * app.bg_speed) as f64;
    }
}

/// Whether the pages move on their own while a video plays, beyond its progress line and
/// time: a drifting background. Without, browsing needs far fewer frames.
pub fn browse_moves(app: &App) -> bool {
    use crate::preset::BgMode;
    let look = app.look();
    if app.flat_bg || app.bg.is_none() || !matches!(page_mode(look), BgMode::Kawarp | BgMode::CoverFullbleed) {
        return false;
    }
    // As `background_clock` and `background` move it.
    let b = &look.background;
    app.anim_bg && matches!(b.mode, BgMode::Kawarp | BgMode::CoverFullbleed) && b.speed > 0.0 && app.bg_speed > 0.0
}

/// The background's flat colour, under its art and gradients.
pub fn base_color(app: &App) -> Color32 {
    // The listener's colour, else a theme file's background, else the theme's own.
    if app.flat_bg {
        app.flat_color.unwrap_or_else(|| app.look().solid())
    } else if theme::file_background().is_some() {
        theme::bg()
    } else {
        app.look().solid()
    }
}

/// The page's colour when it's a flat one (the listener's, or a theme file's): the top and
/// player bars then take it, instead of their own dark or white.
pub fn flat_bar_color(app: &App) -> Option<Color32> {
    (app.flat_bg || theme::file_background().is_some()).then(|| base_color(app))
}

/// The docked or floating player bar's fill at `alpha`; `flat`: the page's colour, if flat.
pub fn bar_fill(flat: Option<Color32>, look: &crate::preset::Preset, alpha: f32) -> Color32 {
    if let Some(c) = flat {
        return c;
    }
    match crate::preset::colour(&look.chrome.bar_color).filter(|_| !theme::light()) {
        Some(c) => theme::with_alpha(c, alpha),
        None => theme::panel(alpha),
    }
}

/// The pages' background brightness `dim`, darker still where art this bright would show
/// through too bright for white text (the shade drawn over it takes about a third off).
fn page_art_dim(dim: f32, brightness: f32) -> f32 {
    dim * crate::art::readable_dim(brightness * dim * (1.0 - 0.335))
}

pub fn background(app: &mut App, ui: &mut Ui, screen: Rect, now: f64) {
    use crate::preset::BgMode;
    background_clock(app, now);
    let look = app.look();
    let b = &look.background;
    let painter = ui.painter().clone();
    if app.flat_bg {
        painter.rect_filled(screen, 0.0, base_color(app));
        theme::set_behind(base_color(app));
        return;
    }
    let mode = page_mode(look);
    // Light pages are the art at full strength under a white wash, a pale tint of the cover.
    let light = theme::light();
    let base = if light { 1.0 } else { (look.app.page_dim.unwrap_or(b.page_dim) * app.bg_brightness).clamp(0.02, 1.0) };
    let dim_for = |brightness: f32| if light { base } else { page_art_dim(base, brightness) };
    let dim = dim_for(app.art_brightness);
    let art = matches!(mode, BgMode::Kawarp | BgMode::CoverStatic | BgMode::CoverFullbleed);
    let bg = app.bg.as_ref().filter(|_| art);
    theme::set_behind(match (&bg, mode) {
        // Where the lists start, under little of the shade below.
        (Some(bg), _) => Color32::from_gray((bg.light() * dim * (1.0 - PAGE_SHADE_TOP) * 255.0) as u8),
        (None, BgMode::Solid) => base_color(app),
        _ => theme::over(theme::with_alpha(app.accent_color(), 0.18 * dim / 0.5), look.solid()),
    });
    // The art is drawn opaque over all of it (alpha 1): the colour would never show.
    if bg.is_none() {
        painter.rect_filled(screen, 0.0, base_color(app));
    }
    if let Some(bg) = bg {
        let blend = app.art_blend_at(now);
        let still = mode == BgMode::CoverStatic;
        let dim_prev = app.art_prev.dim(dim_for);
        bg.note_dims(dim_prev, dim);
        bg.paint(
            &painter,
            screen,
            Params {
                time: app.bg_time as f32,
                blend,
                intensity: if still { 0.0 } else { b.intensity * 0.9 },
                saturation: look.app.page_saturation.unwrap_or(b.saturation * 0.9),
                dim,
                // The cover fading out keeps its own dimming: it is the bright one, often.
                dim_prev,
                scale: look.app.page_scale.unwrap_or((b.scale - 0.08).max(1.0)),
                contrast: look.app.page_contrast,
                dither: b.dither,
                rotate: 0.0,
                alpha: 1.0,
            },
        );
    } else if mode == BgMode::Solid {
        // Plain colour: nothing over it.
    } else {
        vgradient(&painter, screen, theme::with_alpha(app.accent_color(), 0.18 * dim / 0.5), look.solid());
    }
    if light {
        // A solid theme's light colour needs no wash.
        if mode != BgMode::Solid {
            // Background brightness thins or thickens it (212 at 100%).
            let wash = 1.0 - (1.0 - 212.0 / 255.0) / app.bg_brightness;
            painter.rect_filled(screen, 0.0, Color32::from_white_alpha((wash * 255.0).round() as u8));
        }
    } else if mode != BgMode::Solid {
        // Keep text readable: darken toward the bottom and under the sidebar.
        vgradient(&painter, screen, theme::shade(PAGE_SHADE_TOP), theme::shade(0.55));
    }
    // A theme's own gradients over the pages.
    // A wash meant for dark pages would only dirty light ones.
    if let Some([a, px]) = look.app.page_wash.filter(|_| !light) {
        let c = crate::preset::paint(&look.app.page_wash_color, app.accent_color());
        vgradient(&painter, Rect::from_min_size(screen.min, vec2(screen.width(), px)), theme::with_alpha(c, a), Color32::TRANSPARENT);
    }
}

// ------------------------------------------------------------------ sidebar

#[cfg(target_os = "macos")]
pub(super) fn macos_sidebar_button(app: &mut App, ui: &Ui, r: Rect) {
    // Keep keyboard focus when the button moves between the sidebar and the toolbar.
    let resp = ui.interact(r, egui::Id::unique("macos-sidebar-toggle"), Sense::click());
    sidebar_button(app, ui, r, resp);
}

fn sidebar_button(app: &mut App, ui: &Ui, r: Rect, resp: egui::Response) {
    let rail = is_rail(app);
    let label = if rail { crate::tr!("nav-expand-sidebar") } else { crate::tr!("settings-collapse-sidebar") };
    let resp = named(resp, label).on_hover_text(label).on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
    let color = theme::lerp_color(theme::text_dim(), theme::text(), h);
    if cfg!(target_os = "macos") {
        let p = ui.painter();
        let c = r.center();
        let radius = r.height() / 2.0;
        let fill = if resp.is_pointer_button_down_on() { 0.20 } else if rail { 0.10 * h } else { 0.08 + 0.07 * h };
        p.circle_filled(c, radius, theme::glass(fill));
        if !rail {
            p.circle_stroke(c, radius, egui::Stroke::new(1.0, theme::glass(0.12)));
        }
        let glyph = Rect::from_center_size(c, vec2(16.0, 13.0));
        let stroke = egui::Stroke::new(1.4, color);
        p.rect_stroke(glyph, 3.0, stroke, egui::StrokeKind::Inside);
        let divider = glyph.left() + 5.7;
        p.line_segment([pos2(divider, glyph.top() + 1.0), pos2(divider, glyph.bottom() - 1.0)], stroke);
        for dy in [-2.5, 0.0, 2.5] {
            p.circle_filled(pos2(glyph.left() + 3.2, c.y + dy), 0.65, color);
        }
        widgets::focus_ring(ui, &resp, r, radius);
    } else {
        ui.painter().circle_filled(r.center(), 18.0, theme::glass(0.08 * h));
        for dy in [-5.5, 0.0, 5.5] {
            let y = r.center().y + dy;
            ui.painter().line_segment([pos2(r.center().x - 8.0, y), pos2(r.center().x + 8.0, y)], egui::Stroke::new(1.8, color));
        }
    }
    if resp.clicked() {
        app.sidebar_collapsed = !app.sidebar_collapsed;
    }
}

/// How the theme draws nav items.
#[derive(Clone, Copy)]
struct NavLook {
    style: crate::preset::NavStyle,
    radius: f32,
    accent: Color32,
    hover: f32,
    selected: f32,
    outline: f32,
    selected_fill: Option<Color32>,
    bar_px: f32,
}

impl NavLook {
    fn of(app: &App) -> Self {
        let i = &app.look().app.nav_item;
        Self { style: app.look().app.nav, radius: i.radius.unwrap_or((app.look().chrome.radius * 0.6).clamp(4.0, 16.0)), accent: app.accent_color(), hover: i.hover, selected: if theme::light() && !i.selected_fill.is_empty() { 0.12 } else { i.selected }, outline: app.look().app.controls.ghost_outline, selected_fill: crate::preset::colour(&i.selected_fill).filter(|_| !theme::light()), bar_px: i.bar_px }
    }
}

/// A nav item's background in the theme's nav style; returns its icon colour.
/// `h` and `s` are the hover and selected animations (0..1).
fn nav_bg(ui: &Ui, look: NavLook, rect: Rect, h: f32, s: f32) -> Color32 {
    use crate::preset::NavStyle;
    let (nav_r, accent) = (look.radius, look.accent);
    let icon_fg = theme::lerp_color(theme::text_dim(), theme::text(), (h + s).min(1.0));
    if look.outline > 0.0 && h + s > 0.0 {
        ui.painter().rect_stroke(rect, nav_r, egui::Stroke::new(1.0, theme::glass(look.outline * (h + s).min(1.0))), egui::StrokeKind::Inside);
    }
    match look.style {
        NavStyle::Text => {
            ui.painter().rect_filled(rect, nav_r, theme::glass(look.hover * h));
            theme::lerp_color(icon_fg, accent, s)
        }
        NavStyle::Inverse => {
            ui.painter().rect_filled(rect, nav_r, theme::glass(look.hover * h));
            ui.painter().rect_filled(rect, nav_r, theme::with_alpha(theme::text(), s));
            theme::lerp_color(icon_fg, theme::on_text(), s)
        }
        NavStyle::Pill => {
            match look.selected_fill {
                Some(c) => {
                    ui.painter().rect_filled(rect, nav_r, theme::glass(look.hover * h));
                    ui.painter().rect_filled(rect, nav_r, theme::with_alpha(c, look.selected * s));
                }
                None => {
                    ui.painter().rect_filled(rect, nav_r, theme::glass(look.hover * h + look.selected * s));
                }
            }
            icon_fg
        }
        NavStyle::Accent => {
            ui.painter().rect_filled(rect, nav_r, theme::glass(look.hover * h));
            ui.painter().rect_filled(rect, nav_r, theme::with_alpha(accent, 0.22 * s));
            theme::lerp_color(icon_fg, accent, s)
        }
        NavStyle::Bar => {
            ui.painter().rect_filled(rect, nav_r, theme::glass(look.hover * h));
            if let Some(c) = look.selected_fill {
                ui.painter().rect_filled(rect, nav_r, theme::with_alpha(c, look.selected * s));
            }
            let bar = Rect::from_center_size(pos2(rect.left() + 2.0, rect.center().y), vec2(3.0, look.bar_px * s));
            ui.painter().rect_filled(bar, 2.0, accent);
            icon_fg
        }
    }
}

/// The expanded sidebar's width where the theme sets none and it was never dragged (points).
pub const SIDEBAR_W: f32 = 236.0;

/// How much the shade over a dark page's art takes at its top, where it's least.
const PAGE_SHADE_TOP: f32 = 0.12;

/// The least and most the sidebar widens to, the same bounds a theme's own width keeps.
const SIDEBAR_RANGE: (f32, f32) = (200.0, 300.0);

/// Where the width dragged to waits for the next launch: one line in the data folder, as
/// `renderer` keeps its, because a theme's width only says where it starts.
const SIDEBAR_W_FILE: &str = "sidebar_width";

/// The width the edge was dragged to, in bits (`0`: never), so the panel and everything
/// drawn from its width see the drag in the same frame.
static DRAGGED_W: AtomicU32 = AtomicU32::new(0);

/// Whether the saved width was looked for yet: the file is read once, not every frame.
static WIDTH_READ: AtomicBool = AtomicBool::new(false);

/// A saved width, within [`SIDEBAR_RANGE`]; a missing or unreadable file leaves the theme's.
fn parse_sidebar_w(saved: &str) -> Option<f32> {
    saved.trim().parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| v.clamp(SIDEBAR_RANGE.0, SIDEBAR_RANGE.1))
}

/// The width last dragged to, if ever; read from the data folder on the first frame.
fn dragged_w(app: &App) -> Option<f32> {
    if !WIDTH_READ.swap(true, Ordering::Relaxed) {
        let saved = std::fs::read_to_string(app.backend.data_dir().join(SIDEBAR_W_FILE)).ok();
        if let Some(w) = saved.as_deref().and_then(parse_sidebar_w) {
            DRAGGED_W.store(w.to_bits(), Ordering::Relaxed);
        }
    }
    match DRAGGED_W.load(Ordering::Relaxed) {
        0 => None,
        bits => Some(f32::from_bits(bits)),
    }
}

/// The least a dragged sidebar leaves the page.
const PAGE_MIN: f32 = 420.0;

/// The expanded sidebar's width: as dragged, else the theme's, always in range.
pub fn sidebar_w(app: &App, ctx: &egui::Context) -> f32 {
    // A dragged width leaves the page its room in this window.
    let window = ctx.content_rect().width();
    let theme = app.look().app.nav_item.width.unwrap_or(SIDEBAR_W);
    fitted_sidebar_w(dragged_w(app), theme, window - PAGE_MIN)
}

/// The width `dragged` to, no wider than `max`, though never narrower for it than the
/// theme's; else the `theme`'s.
fn fitted_sidebar_w(dragged: Option<f32>, theme: f32, max: f32) -> f32 {
    dragged.map_or(theme, |w| w.min(max).max(w.min(theme))).clamp(SIDEBAR_RANGE.0, SIDEBAR_RANGE.1)
}

/// The width while the edge is held; the panel reads it in the frame it's drawn.
fn set_sidebar_w(w: f32) {
    DRAGGED_W.store(w.clamp(SIDEBAR_RANGE.0, SIDEBAR_RANGE.1).to_bits(), Ordering::Relaxed);
    WIDTH_READ.store(true, Ordering::Relaxed);
}

/// Keeps the width for the next launch: once the edge is let go, not every frame of a drag.
fn save_sidebar_w(app: &App) {
    let bits = DRAGGED_W.load(Ordering::Relaxed);
    if bits == 0 {
        return;
    }
    let file = app.backend.data_dir().join(SIDEBAR_W_FILE);
    if let Err(e) = std::fs::write(&file, format!("{:.0}", f32::from_bits(bits))) {
        log::warn!("sidebar: couldn't save its width to {}: {e}", file.display());
    }
}

/// Back to the theme's width, now and next launch.
fn forget_sidebar_w(app: &App) {
    DRAGGED_W.store(0, Ordering::Relaxed);
    WIDTH_READ.store(true, Ordering::Relaxed);
    let _ = std::fs::remove_file(app.backend.data_dir().join(SIDEBAR_W_FILE));
}

/// The rail's width in this theme.
pub fn rail_w(app: &App) -> f32 {
    app.look().app.nav_item.rail_px.max(60.0).max(super::titlebar::rail_min())
}

/// Whether the sidebar shows as a rail: the listener's choice, turned around in a theme
/// that starts as one, so the same button opens and closes it either way.
pub fn is_rail(app: &App) -> bool {
    app.sidebar_collapsed != app.look().app.nav_item.rail
}

/// How collapsed the sidebar is, 0 (full) to 1 (icon rail), eased over the toggle.
pub fn sidebar_collapse(app: &App, ctx: &egui::Context) -> f32 {
    let t = ctx.animate_bool_with_time(egui::Id::unique("sidebar-collapse"), is_rail(app), 0.28 * theme::speed());
    // Ease in-out: starts and lands gently in both directions.
    t * t * (3.0 - 2.0 * t)
}

/// Whether the top bar starts with the theme's name for the app. Only beside the rail: the
/// open sidebar has the name at its top already, right next to it (#414). And not in a
/// narrow row, which needs the room for the search box.
fn logo_in_bar(tb: &crate::preset::TopBarLook, rail: bool, row_w: f32) -> bool {
    tb.logo_in_bar && !tb.logo_text.is_empty() && rail && row_w >= 620.0
}

/// The theme's name for the app, its last word perhaps in a second colour.
fn logo_name(ui: &mut Ui, logo: &crate::preset::TopBarLook, accent: Color32) -> Rect {
    let c = if logo.logo_color.is_empty() { theme::text() } else { crate::preset::paint(&logo.logo_color, accent) };
    ui.spacing_mut().item_spacing.x = 0.0;
    match logo.logo_text.rsplit_once(' ').filter(|_| !logo.logo_color2.is_empty()) {
        Some((first, last)) => {
            let r1 = ui.label(egui::RichText::new(format!("{first} ")).font(theme::bold(17.0)).color(c)).rect;
            // The second colour is for dark pages.
            let last_color = if theme::light() { theme::text() } else { crate::preset::paint(&logo.logo_color2, accent) };
            let r2 = ui.label(egui::RichText::new(last).font(theme::bold(17.0)).color(last_color)).rect;
            r1.union(r2)
        }
        None => ui.label(egui::RichText::new(&logo.logo_text).font(theme::bold(17.0)).color(c)).rect,
    }
}

/// One layout for both states, so collapsing animates: the panel narrows while the
/// icons keep their column (24 pt from the left) and the labels fade and clip.
/// `drawer`: over the video's view (`drawer.rs`), always all of it.
pub fn sidebar(app: &mut App, ui: &mut Ui, drawer: bool) {
    const ICON_X: f32 = 24.0;
    let t = if drawer { 0.0 } else { sidebar_collapse(app, ui.ctx()) };
    let collapsed = !drawer && is_rail(app);
    let rail_w = rail_w(app);
    let item = app.look().app.nav_item.clone();
    let idle = app.look().app.controls.idle_alpha.clamp(0.5, 1.0);
    // Labels fade out over the first two thirds of collapsing (and back in late).
    let a = ((1.0 - t) * 1.5 - 0.5).clamp(0.0, 1.0);
    // The icons sit `ICON_X` in, which centres them on the theme's rail; a rail made wider
    // (to clear macOS's window buttons) moves them over by half what it added, as it
    // collapses. Only that: elsewhere, and in a theme's own wide rail, they stay put.
    let shift = (rail_w - item.rail_px.max(60.0)).max(0.0) / 2.0 * t;
    let icon_x = ICON_X + shift;

    // Brand row. Laid out on its own, with only its height taken here: on the rail
    // it's wider than the rail, and would widen every row under it past what's seen, their
    // highlights cut off at the rail's edge.
    let row_w = ui.available_width();
    let head_rect = Rect::from_min_size(ui.cursor().min, vec2(row_w, ui.spacing().interact_size.y));
    let mut head = ui.new_child(egui::UiBuilder::new().max_rect(head_rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
    {
        let ui = &mut head;
        ui.spacing_mut().item_spacing.x = 0.0;
        if cfg!(target_os = "macos") {
            ui.add_space(icon_x - 16.0);
        } else {
            ui.add_space(4.0 + shift);
            let (r, resp) = ui.allocate_exact_size(vec2(40.0, 32.0), Sense::click());
            sidebar_button(app, ui, r, resp);
            ui.add_space(8.0);
            ui.multiply_opacity(a);
        }
        let (r, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
        // The app's own mark, whichever app icon is picked; on whole pixels, so it stays sharp.
        let ppp = ui.ctx().pixels_per_point();
        let mark = Rect::from_min_size(r.min.round_to_pixels(ppp), r.size().round_to_pixels(ppp));
        super::pages::icon_at(ui, crate::appicon::get(app.app_icon), mark);
        if cfg!(target_os = "macos") {
            ui.multiply_opacity(a);
        }
        ui.add_space(8.0);
        let logo = app.look().app.top_bar.clone();
        let text_r = if logo.logo_text.is_empty() {
            ui.label(egui::RichText::new(crate::NAME).font(theme::bold(22.0)).color(theme::text())).rect
        } else {
            logo_name(ui, &logo, app.accent_color())
        };
        let clickable = !collapsed || cfg!(target_os = "macos");
        let target = if collapsed { r } else { r.union(text_r) };
        let resp = ui.interact(target, ui.scope_id().with("logo-home"), if clickable { Sense::click() } else { Sense::hover() });
        let resp = named(resp, crate::tr!("settings-home"));
        let resp = if clickable { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
        if resp.clicked() {
            app.actions.push(Action::Go(Page::Home));
        }
    }
    ui.allocate_space(vec2(row_w, head.min_rect().height()));
    ui.add_space(22.0);

    let mut go_to: Option<Page> = None;
    let look = NavLook::of(app);
    let nav_h = if item.rail_labels { lerp(item.height..=item.rail_height.unwrap_or(item.height.max(62.0)), t) } else { lerp(item.height..=item.rail_height.unwrap_or(item.height), t) };
    let here = app.page.clone();
    let on_home = here == Page::Home;
    let settings_open = app.settings_open;
    let nav = |ui: &mut Ui, glyph: char, label: &str, page: Page, selected: bool, go_to: &mut Option<Page>| {
        // Settings open over the page, the page's row isn't the one you're on.
        let selected = selected && (page == Page::Settings || !settings_open);
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), nav_h), Sense::click());
        let mut resp = named(resp, label).on_hover_cursor(egui::CursorIcon::PointingHand);
        // A label too long for a narrowed sidebar ends in "…", in full on hover while it's
        // open all the way.
        let x0 = rect.left();
        let room = rect.right() - item.side_margin - 8.0 - (x0 + 48.0 + item.slide);
        let font = if selected { theme::semibold(15.0) } else { theme::regular(15.0) };
        // Cut at its logical end in a right-to-left language too.
        let text = widgets::galley_based(ui, label, font, Color32::PLACEHOLDER, room, widgets::ui_base());
        // On the rail with labels: a small one-line label under the icon, ending in "…"
        // when it doesn't fit, in full on hover.
        let under = (item.rail_labels && t > 0.5).then(|| widgets::galley_based(ui, label, theme::regular(10.5), Color32::PLACEHOLDER, rect.width() - 2.0 * item.side_margin - 4.0, widgets::ui_base()));
        let under_cut = under.as_ref().is_some_and(|g| widgets::is_elided(g, label));
        let full = ((collapsed && !item.rail_labels) || under_cut || (t < 0.01 && widgets::is_elided(&text, label))).then_some(label);
        if let Some(tip) = full {
            resp = if collapsed { widgets::side_tip(resp, tip) } else { resp.on_hover_text(tip) };
        }
        let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
        let s = theme::anim_bool(ui.ctx(), resp.id.with("s"), selected, 0.2);
        // The icon and label go by the row, not by its highlight, which a theme's
        // `side_margin` insets: so the icons line up with the menu button (on the
        // rail too, centred in their highlight there) (#440).
        let rect = rect.shrink2(vec2(item.side_margin, 0.0));
        let fill_rect = if item.hover_zoom != 1.0 { Rect::from_center_size(rect.center(), rect.size() * (1.0 + (item.hover_zoom - 1.0) * h)) } else { rect };
        let icon_fg = nav_bg(ui, look, fill_rect, h, s);
        if item.press > 0.0 && resp.is_pointer_button_down_on() {
            ui.painter().rect_filled(rect, look.radius, theme::glass(item.press));
        }
        widgets::focus_ring(ui, &resp, rect, look.radius);
        let icon_fg = theme::with_alpha(icon_fg, lerp(idle..=1.0, (h + s).min(1.0)));
        let slid = item.slide * h;
        let icon_y = if under.is_some() { rect.center().y - 9.0 } else { rect.center().y };
        icon_at(ui, pos2(if under.is_some() { rect.center().x } else { x0 + icon_x + slid }, icon_y), glyph, 19.0, icon_fg);
        if let Some(g) = under {
            ui.painter().galley(pos2(rect.center().x, rect.center().y + 14.0) - g.size() / 2.0, g, icon_fg);
        }
        if a > 0.0 {
            let fg = theme::lerp_color(theme::text_dim(), theme::text(), (h + s).min(1.0));
            let fg = match look.style {
                crate::preset::NavStyle::Text => theme::lerp_color(fg, look.accent, s),
                crate::preset::NavStyle::Inverse => theme::lerp_color(fg, theme::on_text(), s),
                _ => fg,
            };
            let at = pos2(x0 + 48.0 + slid, rect.center().y - text.size().y / 2.0);
            ui.painter().galley(at, text, theme::with_alpha(fg, a * lerp(idle..=1.0, (h + s).min(1.0))));
        }
        if resp.clicked() {
            *go_to = Some(page);
        }
    };
    // Over a video there's no search box: its row opens the one with everything.
    let search = Page::Search(String::new(), Default::default());
    if drawer {
        nav(ui, icon::SEARCH, crate::tr!("search"), search.clone(), false, &mut go_to);
    }
    nav(ui, icon::HOUSE, crate::tr!("settings-home"), Page::Home, on_home, &mut go_to);
    for (glyph, label, page) in [
        (icon::SHORTS, crate::tr!("shorts"), Page::Shorts),
        (icon::CHARTS, crate::tr!("charts"), Page::Charts { hyped: false }),
        (icon::USERS, crate::tr!("following"), Page::Following),
        (icon::HISTORY, crate::tr!("history"), Page::History),
        (icon::CLOCK, crate::tr!("watch-later"), Page::Shelf(crate::account::Shelf::WatchLater)),
        (icon::THUMBS_UP, crate::tr!("liked"), Page::Liked),
        (icon::LIST_VIDEO, crate::tr!("playlists"), Page::Playlists),
        (icon::DOWNLOAD, crate::tr!("downloads"), Page::Downloads),
    ] {
        if matches!(page, Page::Shelf(_)) && !app.account.on() || page == Page::Shorts && !app.shorts.show {
            continue;
        }
        let on = page == here || page == Page::Playlists && matches!(here, Page::Playlist(_) | Page::Online(_)) || matches!(page, Page::Charts { .. }) && matches!(here, Page::Charts { .. } | Page::Chart { .. });
        let ring = page == Page::Downloads;
        nav(ui, glyph, label, page, on, &mut go_to);
        if ring && a > 0.5 {
            let end = ui.cursor().top() - ui.spacing().item_spacing.y - nav_h / 2.0;
            super::downloads::ring(ui, app, pos2(ui.max_rect().right() - 20.0, end));
        }
    }
    ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
        nav(ui, icon::SETTINGS, crate::tr!("settings-title"), Page::Settings, app.settings_open, &mut go_to);
        super::account::sidebar_row(app, ui, nav_h, icon_x, a);
        if !item.hide_divider {
            ui.add_space(8.0);
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
            ui.painter().rect_filled(line, 0.0, theme::glass(0.08));
        }
    });
    if let Some(page) = go_to {
        app.drawer.close();
        if page == search {
            app.palette.open_up();
        } else {
            app.actions.push(Action::Go(page));
        }
    }
}

/// The sidebar's edge, held.
#[derive(Clone, Copy, Default)]
struct Grab {
    /// How far right of the edge it was grabbed.
    off: f32,
    /// Where it was pressed.
    from: f32,
    /// The pointer's moved since: only then does the width follow it.
    moved: bool,
    /// Where the width last followed it: a pointer held still doesn't widen it into room
    /// that opens meanwhile.
    last: f32,
    /// The width changed for it, so it's kept once let go.
    changed: bool,
}

fn sidebar_grab_id() -> egui::Id {
    egui::Id::unique("sidebar-resize-grab")
}

/// Its edge is held, so it stays draggable till let go, under the video too.
pub fn sidebar_resizing(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<Grab>(sidebar_grab_id()).is_some())
}

/// Let go of a drag while the edge isn't drawn (the video over it, full screen): the
/// width it had is kept.
pub fn sidebar_resize_settle(app: &App, ctx: &egui::Context) {
    if !ctx.input(|i| i.pointer.any_down()) && ctx.data_mut(|d| d.remove_temp::<Grab>(sidebar_grab_id())).is_some_and(|g| g.changed) {
        set_sidebar_w(sidebar_w(app, ctx));
        save_sidebar_w(app);
    }
}

/// The open sidebar's right edge drags to any width in [`SIDEBAR_RANGE`]; a double click
/// puts back the theme's. `drawn` is the sidebar as painted, inside the panel's outer
/// margin (a floating sidebar's gap), and the sidebar is on the left in every language.
pub fn sidebar_resize_handle(app: &mut App, ctx: &egui::Context, drawn: Rect) {
    let x = drawn.right();
    // Inside the sidebar, so it takes nothing from the page, and clear of the title bar's
    // row, which moves the window.
    let edge = Rect::from_min_max(pos2(x - 6.0, drawn.top() + super::titlebar::HEIGHT), pos2(x, drawn.bottom()));
    egui::Area::new(egui::Id::unique("sidebar-resize")).order(egui::Order::Middle).fixed_pos(edge.min).show(ctx, |ui| {
        let resp = ui.allocate_rect(edge, Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        let resp = named(resp, crate::tr!("nav-resize-sidebar"));
        // How far right of the edge it was grabbed (within the strip, should the window have
        // changed since), so the edge stays under the pointer, past either end and back too;
        // and whether it's moved. From the press: what it moved before it counted as a drag
        // counts too.
        let grab = sidebar_grab_id();
        if resp.drag_started()
            && let Some(p) = ctx.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos())
        {
            ctx.data_mut(|d| d.insert_temp(grab, Grab { off: (p.x - x).clamp(-6.0, 0.0), from: p.x, last: p.x, ..Grab::default() }));
        }
        // The release frame's move counts too, up to where it was let go.
        let released = resp.drag_stopped().then(|| ctx.input(|i| i.events.iter().rev().find_map(|e| match e {
            egui::Event::PointerButton { pos, pressed: false, .. } => Some(*pos),
            _ => None,
        })));
        if (resp.dragged() || resp.drag_stopped())
            && let (Some(p), Some(mut g)) = (released.flatten().or(resp.interact_pointer_pos()), ctx.data(|d| d.get_temp::<Grab>(grab)))
        {
            // Only once the pointer moves: an edge held still, while the window changes, doesn't pin the width it has then.
            g.moved |= (p.x - g.from).abs() > 0.5;
            let step = g.moved && p.x != g.last;
            g.last = p.x;
            let now = sidebar_w(app, ctx);
            let w = now + (p.x - g.off - x);
            if step && g.changed {
                // Its width now, capped or not: where the pointer is once the room opens.
                set_sidebar_w(w);
            } else if step && (w.clamp(SIDEBAR_RANGE.0, SIDEBAR_RANGE.1) - now).abs() > 0.1 {
                // Pulled past what the window has room for, it stays as wide as it was
                // dragged before (a width kept for a wider window).
                let was = DRAGGED_W.load(Ordering::Relaxed);
                set_sidebar_w(w);
                if (sidebar_w(app, ctx) - now).abs() > 0.1 {
                    g.changed = true;
                } else {
                    DRAGGED_W.store(was, Ordering::Relaxed);
                }
            }
            ctx.data_mut(|d| d.insert_temp(grab, g));
        }
        if !resp.dragged() && ctx.data_mut(|d| d.remove_temp::<Grab>(grab)).is_some_and(|g| g.changed) {
            // As wide as it ended up, not as far as the pointer went past the window's room.
            set_sidebar_w(sidebar_w(app, ctx));
            save_sidebar_w(app);
        }
        if resp.double_clicked() {
            forget_sidebar_w(app);
        }
        // A line where the edge will go, under the pointer.
        let shown = theme::anim_bool(ctx, "sidebar-resize-hover", resp.hovered() || resp.dragged(), 0.12);
        if shown > 0.0 {
            ui.painter().line_segment([pos2(x, edge.top()), pos2(x, edge.bottom())], egui::Stroke::new(2.0, theme::with_alpha(theme::text(), 0.3 * shown)));
        }
    });
}

// ------------------------------------------------------------------ top bar

/// Leading space before the search box and its width: `(lead, width)`.
///
/// Off, the box sits beside the navigation controls. On, it centers in `row` (or within the
/// capsule when `capsule_px` is set), clamped between `left_edge` and the right-side controls
/// so nothing overlaps on narrow windows.
fn search_box_layout(
    row: egui::Rangef,
    left_edge: f32,
    reserve: f32,
    width_range: (f32, f32),
    capsule_px: Option<f32>,
    centered: bool,
) -> (f32, f32) {
    let (narrowest, max_px) = width_range;
    let widest = max_px.max(narrowest);
    if !centered {
        let avail = (row.max - left_edge).max(0.0);
        return (0.0, (avail - reserve).clamp(narrowest, widest));
    }
    let span_max = capsule_px.map_or(row.max, |max| (row.min + max).min(row.max));
    let right_limit = capsule_px.map_or(row.max - reserve, |max| (row.max - reserve).min(row.min + max - 16.0));
    let width = (right_limit - left_edge).clamp(narrowest, widest);
    let ideal_left = (row.min + span_max) * 0.5 - width * 0.5;
    let max_left = (right_limit - width).max(left_edge);
    let box_left = ideal_left.clamp(left_edge, max_left);
    (box_left - left_edge, width)
}

/// The least blur behind a frosted top row, in points: any less and rows scrolled under
/// the back and forward buttons stay sharp enough to read through them.
const MIN_TOP_BLUR: f32 = 24.0;
/// How far the frost reaches below the row, fading out, so the page melts into it.
const TOP_FROST_BELOW: f32 = 20.0;
/// How much of the blurred art's highlights the top row rolls off (0 to 1), so its controls
/// stay readable over bright pictures without a dark shade.
const TOP_FROST_TAME: f32 = 1.0;

pub fn top_bar(app: &mut App, ui: &mut Ui) -> Rect {
    let tb = &app.look().app.top_bar;
    let search_h = app.look().app.search_look.height;
    // What the theme puts behind the row, under its widgets.
    let flat = flat_bar_color(app);
    let glass = app.look().app.glass.top_bar.filter(|_| !theme::light() && flat.is_none());
    // The page runs under the row only with working glass; without it, it starts below.
    let under = glass.filter(|_| crate::shader::glass_ready());
    if tb.capsule_px.is_none() && (tb.band.is_some() || under.is_some()) && !theme::light() {
        let shade = |a: f32| flat.map_or_else(|| theme::shade(a), |c| theme::with_alpha(c, a));
        let r = ui.max_rect();
        let screen = ui.ctx().content_rect();
        let [a, px] = tb.band.unwrap_or([0.0, search_h + 34.0]);
        let band = Rect::from_min_max(pos2(r.left() - 28.0, screen.top()), pos2(r.right(), r.top() + px));
        let scrolled = (app.page_scrolled / 40.0).clamp(0.0, 1.0);
        let on = if tb.band_on_scroll { scrolled } else { 1.0 };
        // The band takes the pointer from what's scrolled under it.
        if let Some(g) = under {
            let back = Rect::from_min_size(band.min, vec2(band.width(), r.top() + search_h + 6.0 - screen.top()));
            ui.interact(back, ui.scope_id().with("band-back"), Sense::click_and_drag());
            // It runs up over the window's top, so it moves the window as the title bar would.
            super::titlebar::drag_area_over_search(ui, back, "band-back");
            // Fully blurred behind everything in the row, then fading out a little way into the
            // page below it, so what scrolls up dissolves before it reaches the controls and
            // the frost never ends in a line. It's there only once the page has moved, so at
            // rest the row is clear.
            let row_bottom = r.top() + search_h.max(42.0) + 6.0;
            let frosted = band.with_max_y(row_bottom + TOP_FROST_BELOW);
            let look = [g[0].max(MIN_TOP_BLUR), g[1], g[2]];
            crate::shader::frost_under_controls(ui.painter(), frosted, crate::shader::Frost { look, radius: 0.0, opacity: scrolled, fade: TOP_FROST_BELOW + 12.0 }, 28.0, TOP_FROST_TAME);
            if a > 0.0 {
                // The theme's own tint keeps its shape: down to where the page starts.
                let top = crate::preset::colour(&tb.band_color).filter(|_| flat.is_none()).map_or(shade(a * on), |c| theme::with_alpha(c, a * on));
                fade_out_down(ui.painter(), band.with_max_y(row_bottom), (search_h.max(42.0) * 0.8).round(), 28.0, top);
            }
        } else if a > 0.0 {
            let top = crate::preset::colour(&tb.band_color).filter(|_| flat.is_none()).map_or(shade(a * on), |c| theme::with_alpha(c, a * on));
            smooth_vgradient(ui.painter(), band, top, Color32::TRANSPARENT);
        }
    }
    if let Some(max) = tb.capsule_px {
        let r = ui.max_rect();
        // Ends just past the search box (where it was last frame), not across the empty row.
        let box_right = ui.ctx().data(|d| d.get_temp::<f32>(egui::Id::unique("search-box-right")));
        let w = box_right.map_or(r.width().min(max), |x| (x + 16.0 - r.left()).min(r.width()).min(max));
        let pill = Rect::from_min_size(r.min - vec2(10.0, 6.0), vec2(w + 4.0, search_h + 12.0));
        // Dark glass on dark pages, light on light ones, so the box in it stays readable.
        let fill = if let Some(c) = flat { c } else if theme::light() { theme::with_alpha(Color32::WHITE, tb.capsule[0]) } else { theme::shade(tb.capsule[0]) };
        if let Some(g) = glass {
            ui.interact(pill, ui.scope_id().with("capsule-back"), Sense::click_and_drag());
            super::titlebar::drag_area_over_search(ui, pill, "capsule-back");
            crate::shader::frost_contained(ui.painter(), pill, crate::shader::Frost { look: g, radius: tb.capsule[1].min(127.0), opacity: 1.0, fade: 0.0 }, 0.0);
        }
        ui.painter().rect_filled(pill, tb.capsule[1].min(127.0), fill);
        ui.painter().rect_stroke(pill, tb.capsule[1].min(127.0), egui::Stroke::new(1.0, theme::glass(0.08)), egui::StrokeKind::Inside);
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        // Clear of macOS's traffic lights, should the row start under them.
        let gap = super::titlebar::left_gap(ui.ctx(), ui.max_rect(), 0.0);
        if gap > 0.0 {
            ui.add_space(gap);
        }
        let show_logo = logo_in_bar(tb, is_rail(app), ui.available_width());
        let brand = |app: &mut App, ui: &mut Ui| {
            ui.add_space(6.0);
            let accent = app.accent_color();
            let text_r = ui.allocate_ui_with_layout(vec2(136.0, app.look().app.search_look.height.max(30.0)), egui::Layout::left_to_right(egui::Align::Center), |ui| logo_name(ui, tb, accent)).inner;
            let resp = named(ui.interact(text_r, ui.scope_id().with("bar-logo-home"), Sense::click()), crate::tr!("settings-home")).on_hover_cursor(egui::CursorIcon::PointingHand);
            if resp.clicked() {
                app.actions.push(Action::Go(Page::Home));
            }
            ui.add_space(10.0);
        };
        if show_logo && !cfg!(target_os = "macos") {
            brand(app, ui);
        }
        #[cfg(target_os = "macos")]
        ui.add_space((36.0 + ui.spacing().item_spacing.x) * sidebar_collapse(app, ui.ctx()));
        let step = |ui: &mut Ui, glyph: char, name: &str, on: bool| {
            // Nowhere to go: there, but faint.
            ui.scope(|ui| {
                if !on {
                    ui.set_opacity(0.35);
                }
                icon_button(ui, glyph, 20.0, name, false)
            })
            .inner
        };
        let back = step(ui, icon::CHEVRON_LEFT, crate::tr!("nav-back"), app.can_go_back());
        if back.clicked() {
            app.nav_back(ui.ctx());
        }
        if step(ui, icon::CHEVRON_RIGHT, crate::tr!("nav-forward"), !app.forward.is_empty()).clicked() {
            app.nav_forward();
        }
        if show_logo && cfg!(target_os = "macos") {
            brand(app, ui);
        }
        ui.add_space(12.0);

        let (reserve, narrowest) = (20.0, 240.0);
        let sl = &app.look().app.search_look;
        let (lead, width) = search_box_layout(
            ui.max_rect().x_range(),
            ui.cursor().left(),
            reserve,
            (narrowest, sl.max_px),
            tb.capsule_px,
            app.centered_search_bar,
        );
        if lead > 0.0 {
            ui.add_space(lead);
        }
        // Anywhere on the pill focuses the box, not just on the text area inside it.
        let (rect, field) = ui.allocate_exact_size(vec2(width, sl.height.max(30.0)), Sense::click());
        // Where the box is, for the drag areas drawn behind it next pass: a drag that starts
        // in it selects text, and never moves the window.
        super::titlebar::set_search_box(ui.ctx(), rect);
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("search-box-right"), rect.right()));
        let box_look = &app.look().app;
        // At most a pill, whatever the box's height.
        let box_r = box_look.search_radius.min(rect.height() / 2.0);
        if let Some(g) = box_look.glass.search.filter(|_| !theme::light()) {
            crate::shader::frost(ui.painter(), rect, crate::shader::Frost { look: g, radius: box_r, opacity: 1.0, fade: 0.0 });
        }
        let field = field.on_hover_cursor(egui::CursorIcon::Text);
        let focus = theme::anim_bool(ui.ctx(), "search-focus", app.search_focused, 0.2);
        let rest = egui::lerp(box_look.controls.idle_alpha.clamp(0.5, 1.0)..=1.0, focus);
        let fill = match crate::preset::colour(&sl.color).filter(|_| !theme::light()) {
            Some(c) => theme::with_alpha(c, box_look.search_alpha * rest + 0.05 * focus),
            // A theme's own box colour is for dark pages: on light ones, the usual faint fill.
            None if !sl.color.is_empty() => theme::glass(0.09 * rest + 0.05 * focus),
            None => theme::glass(box_look.search_alpha * rest + 0.05 * focus),
        };
        widgets::fill_rounded(ui, rect, box_r, fill);
        let edge = box_look.search_border.max(0.25 * focus);
        if edge > 0.0 {
            ui.painter().rect_stroke(rect, box_r, egui::Stroke::new(1.0, theme::glass(edge)), egui::StrokeKind::Inside);
        }
        let focus_color = crate::preset::colour_or(&sl.focus_color, app.accent_color());
        if let Some(c) = focus_color.filter(|_| focus > 0.0) {
            if sl.underline {
                ui.painter().hline(rect.shrink2(vec2(box_r, 0.0)).x_range(), rect.bottom() - 1.0, egui::Stroke::new(2.0, theme::with_alpha(c, focus)));
            } else {
                ui.painter().rect_stroke(rect, box_r, egui::Stroke::new(1.0, theme::with_alpha(c, focus)), egui::StrokeKind::Inside);
            }
            if sl.focus_ring > 0.0 {
                ui.painter().rect_stroke(rect.expand(sl.focus_ring), box_r + sl.focus_ring, egui::Stroke::new(sl.focus_ring, theme::with_alpha(c, 0.3 * focus)), egui::StrokeKind::Inside);
            }
        }
        let search_icon = if sl.accent_icon { app.accent_color() } else { theme::text_dim() };
        icon_at(ui, pos2(rect.left() + 22.0, rect.center().y), icon::SEARCH, 17.0, search_icon);
        let clearable = !app.search_text.is_empty();
        let inner = Rect::from_min_max(pos2(rect.left() + 42.0, rect.top() + 4.0), pos2(rect.right() - if clearable { 46.0 } else { 16.0 }, rect.bottom() - 4.0));
        // A link pasted in takes the box, rather than join what's in it.
        if app.search_focused && ui.input(|i| link::pasted(&i.events).is_some()) {
            app.search_text.clear();
        }
        super::suggest::keys(app, ui);
        let hint = crate::tr!("home-search");
        let edit = ui.put(
            inner,
            egui::TextEdit::singleline(&mut app.search_text)
                .hint_text(egui::RichText::new(hint).color(theme::text_faint()))
                .font(theme::regular(15.0))
                .frame(egui::Frame::NONE)
                .align(egui::Align2::LEFT_CENTER)
                .desired_width(inner.width()),
        ).accessible_name(hint);
        app.search_focused = edit.has_focus();
        if clearable {
            let x = Rect::from_center_size(pos2(rect.right() - 25.0, rect.center().y), Vec2::splat(30.0));
            let resp = named(ui.interact(x, ui.scope_id().with("search-clear"), Sense::click()), crate::tr!("nav-clear-search")).on_hover_cursor(egui::CursorIcon::PointingHand);
            let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
            if h > 0.0 {
                ui.painter().circle_filled(x.center(), 15.0, theme::glass(0.10 * h));
            }
            icon_at(ui, x.center(), icon::X, 16.0, theme::lerp_color(theme::text_dim(), theme::text(), h));
            if resp.clicked() {
                app.search_text.clear();
                edit.request_focus();
            }
        }
        if field.clicked() || ui.input(|i| i.modifiers.command && !i.modifiers.shift && i.key_pressed(egui::Key::F)) {
            edit.request_focus();
        }
        if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            app.open_typed();
        }
        super::suggest::list(app, ui, rect);
        if app.buffering() {
            ui.add_space(10.0);
            widgets::loader(ui);
        }
        back.rect
    }).inner
}

// ------------------------------------------------------------------ player bar

/// Where the floating bar is in its panel, `slot`: narrower than it in some themes.
pub fn floating_rect(look: &crate::preset::Preset, slot: Rect) -> Rect {
    match look.chrome.bar_max_px {
        Some(w) if slot.width() > w => Rect::from_center_size(slot.center(), vec2(w, slot.height())),
        _ => slot,
    }
}

/// Where the floating bar is beside a sidebar as tall as the window. `slot` is its panel
/// without the sidebar, `left` where the sidebar's panel leaves it to start.
pub fn floating_rect_beside(look: &crate::preset::Preset, slot: Rect, left: f32) -> Rect {
    let beside = floating_rect(look, slot.with_min_x(left));
    match look.chrome.bar_align {
        crate::preset::BarAlign::Content => beside,
        // No wider than it is beside the sidebar, so it only ever has to move right.
        crate::preset::BarAlign::Window => beside.translate(vec2((slot.center().x - beside.width() / 2.0).max(left) - beside.left(), 0.0)),
    }
}

/// The floating bar, over the page. `slot`: its panel.
pub fn floating_bar(app: &mut App, ui: &mut Ui, slot: Rect, now: f64) {
    let look = app.look();
    let r = floating_rect(look, slot);
    let radius = look.chrome.bar_radius.min(r.height() / 2.0);
    // Takes the pointer from the page under it, also between the buttons.
    ui.interact(r, ui.scope_id().with("bar-back"), Sense::click());
    let [sy, sb, sa] = look.chrome.bar_shadow.unwrap_or([0.0, 24.0, 0.45]);
    widgets::soft_shadow(ui, r.translate(vec2(0.0, sy)), radius, sb, sa);
    let bar_alpha = look.app.bar_alpha.clamp(0.0, 1.0);
    let flat = flat_bar_color(app);
    let glass = look.app.glass.bar.filter(|_| crate::shader::glass_ready() && !theme::light() && flat.is_none());
    if let Some(g) = glass {
        crate::shader::frost(ui.painter(), r, crate::shader::Frost { look: g, radius, opacity: 1.0, fade: 0.0 });
    }
    // With no real blur: the art's colour through it, what a blur of the page would show.
    let fill = if glass.is_some() { bar_fill(flat, look, bar_alpha) } else { bar_fill(flat, look, (bar_alpha + 0.07).min(1.0)) };
    let fill = match look.chrome.bar_np_alpha.filter(|_| app.watching) {
        Some(a) => theme::shade(a),
        None => fill,
    };
    ui.painter().rect_filled(r, radius, fill);
    let edge = look.chrome.bar_border_alpha.unwrap_or(if look.app.bar_border { 0.14 } else { 0.08 });
    if !(look.chrome.bar_np_no_edge && app.watching) {
        let c = crate::preset::colour(&look.chrome.bar_edge_color).map_or(theme::glass(edge), |c| theme::with_alpha(c, edge));
        ui.painter().rect_stroke(r, radius, egui::Stroke::new(1.0, c), egui::StrokeKind::Inside);
    }
    let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(r));
    bar.set_clip_rect(r);
    super::bar::player_bar(app, &mut bar, now);
}

// ------------------------------------------------------------------ toast

/// Timed by `super::clock`, as the toast's time runs out in `logic`.
pub fn toast(app: &mut App, ctx: &egui::Context) {
    let now = super::clock();
    let Some((msg, shown)) = &app.toast else { return };
    if *shown < 0.0 {
        return;
    }
    let (msg, shown) = (msg.clone(), *shown);
    let age = (now - shown) as f32;
    let tl = app.look().app.toast_look.clone();
    let hold = app.toast_hold();
    // With animations off it's there from its first frame, not a frame later.
    let shown = if theme::anim_off() { 1.0 } else { theme::ease_out(age / theme::secs(0.25) as f32) };
    let t = shown * (1.0 - ((age - hold) / theme::secs(0.4) as f32).clamp(0.0, 1.0));
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::unique("toast"))
        .order(egui::Order::Tooltip)
        .pivot(Align2::CENTER_BOTTOM)
        // Above the player bar; in the mini player, over the strip's middle.
        .fixed_pos(Pos2::new(screen.center().x, if screen.height() < 200.0 { screen.center().y + 22.0 } else { screen.bottom() - 104.0 } + 14.0 * (1.0 - t)))
        .show(ctx, |ui| {
            ui.set_opacity(t);
            let glass = app.look().app.glass.toast.filter(|_| crate::shader::glass_ready());
            // One radius for the frost and the frame, so the frost doesn't show past a capped corner.
            let radius = tl.radius.clamp(0.0, 40.0);
            if let (Some(g), Some(last)) = (glass, ctx.memory(|m| m.area_rect(egui::Id::unique("toast")))) {
                crate::shader::frost(ui.painter(), last, crate::shader::Frost { look: g, radius, opacity: t, fade: 0.0 });
            }
            egui::Frame::new()
                .fill(match crate::preset::colour(&tl.color).filter(|_| !theme::light()) {
                    // A pale see-through toast under light text only works frosted.
                    Some(c) if glass.is_none() && tl.alpha < 0.6 && tl.text_color.is_empty() && c.r() as u32 + c.g() as u32 + c.b() as u32 > 380 => theme::menu_fill_solid(),
                    Some(c) => theme::with_alpha(c, if glass.is_some() { tl.alpha } else { tl.alpha.max(0.85) }),
                    None if glass.is_some() => theme::menu_fill(),
                    None => theme::menu_fill_solid(),
                })
                .stroke(if tl.border[1] > 0.0 { egui::Stroke::new(tl.border[1], theme::glass(tl.border[0])) } else if glass.is_some() { ui.style().visuals.window_stroke } else { egui::Stroke::NONE })
                .corner_radius(radius as u8)
                .inner_margin(egui::Margin::symmetric(18, 12))
                .shadow(if glass.is_some() { ui.style().visuals.popup_shadow } else { egui::epaint::Shadow { offset: [0, 8], blur: 24, spread: 0, color: theme::shade(0.45) } })
                .show(ui, |ui| {
                    ui.set_max_width(520.0);
                    let color = crate::preset::colour(&tl.text_color).filter(|_| !theme::light()).unwrap_or_else(theme::text);
                    ui.label(widgets::ui_text(&msg, theme::regular(14.0), color));
                });
        });
    // Frames only while it fades in or out; in between it just waits.
    if (theme::secs(0.25) as f32..hold).contains(&age) {
        ctx.request_repaint_after(std::time::Duration::from_secs_f32(hold - age));
    } else if age < hold + theme::secs(0.4) as f32 {
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::{BG_BRIGHTNESS, BG_SPEED, fitted_sidebar_w, floating_rect, floating_rect_beside, load_anim_speed, load_factor, logo_in_bar, parse_sidebar_w, save_anim_speed, search_box_layout};

    /// The bars take a flat page colour, and are unchanged without one.
    #[test]
    fn bars_follow_a_flat_background() {
        let look = &crate::preset::all()[0];
        let c = egui::Color32::from_rgb(10, 80, 120);
        assert_eq!(super::bar_fill(Some(c), look, 0.5), c);
        assert_ne!(super::bar_fill(None, look, 1.0), c);
    }

    /// Beside a sidebar as tall as the window, the floating bar is in the middle of the window
    /// or of what's beside the sidebar, and never over the sidebar.
    #[test]
    fn a_floating_bar_keeps_clear_of_a_full_height_sidebar() {
        use crate::preset::{BarAlign, Preset};
        // The sidebar is 236 wide, the bar's margin 14.
        let at = |window: f32, align: BarAlign, max: Option<f32>| {
            let mut look = Preset::default();
            look.chrome.bar_align = align;
            look.chrome.bar_max_px = max;
            let slot = egui::Rect::from_min_max(egui::pos2(14.0, 700.0), egui::pos2(window - 14.0, 772.0));
            let r = floating_rect_beside(&look, slot, 250.0);
            assert!(r.left() >= 250.0 && r.right() <= slot.right() && r.y_range() == slot.y_range(), "{r:?} in {window}");
            // With no sidebar in the way, it's where it always was.
            assert_eq!(floating_rect_beside(&look, slot, slot.left()), floating_rect(&look, slot));
            (r.left(), r.right())
        };
        // Room for both: each in its own middle.
        assert_eq!(at(1400.0, BarAlign::Window, Some(800.0)), (300.0, 1100.0));
        assert_eq!(at(1400.0, BarAlign::Content, Some(800.0)), (418.0, 1218.0));
        // The window's middle would put it over the sidebar: moved right, just clear of it.
        assert_eq!(at(1000.0, BarAlign::Window, Some(600.0)), (250.0, 850.0));
        assert_eq!(at(1000.0, BarAlign::Content, Some(600.0)), (318.0, 918.0));
        // No narrower limit than the room beside the sidebar: all of it, either way.
        for align in [BarAlign::Window, BarAlign::Content] {
            assert_eq!(at(760.0, align, Some(600.0)), (250.0, 746.0));
            assert_eq!(at(1400.0, align, None), (250.0, 1386.0));
            assert_eq!(at(1400.0, align, Some(5000.0)), (250.0, 1386.0));
        }
    }

    /// A theme with the app's name in the top bar shows it there only beside the rail: the
    /// open sidebar has it at its top already (#414).
    #[test]
    fn the_apps_name_shows_once() {
        let bar: &crate::preset::TopBarLook = &serde_json::from_str(r#"{"logo_text": "YouTube Music", "logo_in_bar": true}"#).unwrap();
        assert!(logo_in_bar(bar, true, 1200.0));
        assert!(!logo_in_bar(bar, false, 1200.0));
        assert!(!logo_in_bar(bar, true, 500.0));
    }

    /// Unsaved or unreadable, the sidebar is the theme's width; saved, it stays in range.
    #[test]
    fn a_saved_sidebar_width_keeps_to_its_range() {
        assert_eq!(parse_sidebar_w("240"), Some(240.0));
        assert_eq!(parse_sidebar_w(" 236\n"), Some(236.0));
        assert_eq!(parse_sidebar_w("10"), Some(200.0));
        assert_eq!(parse_sidebar_w("5000"), Some(300.0));
        assert_eq!(parse_sidebar_w("NaN"), None);
        assert_eq!(parse_sidebar_w(""), None);
        assert_eq!(parse_sidebar_w("wide"), None);
    }

    /// A dragged width leaves the page its room, but the window never takes it below the
    /// theme's; never dragged, it's the theme's.
    #[test]
    fn a_dragged_sidebar_leaves_the_page_room() {
        assert_eq!(fitted_sidebar_w(None, 236.0, 100.0), 236.0);
        assert_eq!(fitted_sidebar_w(Some(290.0), 236.0, 1000.0), 290.0);
        assert_eq!(fitted_sidebar_w(Some(290.0), 236.0, 250.0), 250.0);
        assert_eq!(fitted_sidebar_w(Some(290.0), 236.0, 100.0), 236.0);
        assert_eq!(fitted_sidebar_w(Some(210.0), 236.0, 100.0), 210.0);
    }

    /// Unsaved or unreadable, the background is the theme's own; saved, it stays in range.
    #[test]
    fn background_factors_default_to_the_theme() {
        assert_eq!(load_factor(None, BG_SPEED), 1.0);
        assert_eq!(load_factor(Some("NaN".into()), BG_BRIGHTNESS), 1.0);
        assert_eq!(load_factor(Some("x".into()), BG_SPEED), 1.0);
        assert_eq!(load_factor(Some("1.50".into()), BG_SPEED), 1.5);
        assert_eq!(load_factor(Some("9".into()), BG_BRIGHTNESS), BG_BRIGHTNESS.1);
        assert_eq!(load_factor(Some("0".into()), BG_SPEED), BG_SPEED.0);
        // Off its steps (an older or hand-edited save), it comes back onto them.
        assert_eq!(load_factor(Some("1.05".into()), BG_SPEED), 1.0);
        assert_eq!(load_factor(Some("0.93".into()), BG_BRIGHTNESS), 0.9);
    }

    /// Animation speed goes from the theme's own up to four times as fast, in quarters.
    #[test]
    fn a_saved_animation_speed_loads_on_its_steps_and_in_range() {
        let load = |v: &str| load_factor(Some(v.to_owned()), crate::theme::ANIM_SPEED_RANGE);
        assert_eq!(load_factor(None, crate::theme::ANIM_SPEED_RANGE), 1.0);
        assert_eq!(load("2.00"), 2.0);
        assert_eq!(load("1.3"), 1.25);
        assert_eq!(load("0.5"), 1.0);
        assert_eq!(load("9"), 4.0);
        assert_eq!(load("0"), 1.0);
        assert_eq!(load("fast"), 1.0);
        assert_eq!(load("NaN"), 1.0);
        // Off, the step past the fastest, comes back as Off; a number never loads as it.
        assert_eq!(load_anim_speed(Some(save_anim_speed(crate::theme::ANIM_OFF))), crate::theme::ANIM_OFF);
        assert_eq!(load_anim_speed(Some(save_anim_speed(2.5))), 2.5);
        assert_eq!(load_anim_speed(Some("1000".into())), 4.0);
        assert_eq!(load_anim_speed(None), 1.0);
    }

    /// Off by default, the search box stays beside the navigation buttons with no leading gap.
    #[test]
    fn search_box_layout_defaults_to_left_aligned() {
        let row = egui::Rangef::new(28.0, 1228.0);
        let (lead, w) = search_box_layout(row, 168.0, 70.0, (240.0, 460.0), None, false);
        assert_eq!(lead, 0.0);
        assert_eq!(w, 460.0);

        let (lead, w) = search_box_layout(egui::Rangef::new(28.0, 528.0), 168.0, 70.0, (240.0, 460.0), None, false);
        assert_eq!(lead, 0.0);
        assert_eq!(w, 290.0);
    }

    /// Centered on a wide row, the search box sits on the row's midpoint; on narrow rows it
    /// clamps against left and right controls without overlapping either.
    #[test]
    fn centered_search_box_centers_when_wide_and_clamps_when_narrow() {
        // Wide row: centered on (28 + 1228) / 2 = 628.
        let row = egui::Rangef::new(28.0, 1228.0);
        let left_edge = 168.0;
        let reserve = 70.0;
        let (lead, w) = search_box_layout(row, left_edge, reserve, (240.0, 460.0), None, true);
        let box_left = left_edge + lead;
        assert_eq!(w, 460.0);
        assert_eq!(box_left + w * 0.5, 628.0);
        assert!(box_left >= left_edge);
        assert!(box_left + w <= row.max - reserve);

        // Narrow row where ideal center would cross left controls: clamps to left_edge.
        let narrow = egui::Rangef::new(0.0, 700.0);
        let (lead, w) = search_box_layout(narrow, 160.0, 70.0, (240.0, 460.0), None, true);
        assert_eq!(lead, 0.0);
        assert_eq!(w, 460.0);
        assert!(160.0 + lead + w <= narrow.max - 70.0);

        // Asymmetric right reserve (e.g. window buttons): clamps clear of the right reserve.
        let row = egui::Rangef::new(0.0, 800.0);
        let (lead, w) = search_box_layout(row, 140.0, 280.0, (240.0, 300.0), None, true);
        let box_left = 140.0 + lead;
        assert_eq!(w, 300.0);
        assert!(box_left >= 140.0);
        assert_eq!(box_left + w, row.max - 280.0);

        // Cramped row narrower than narrowest: falls back to left_edge at narrowest width.
        let cramped = egui::Rangef::new(0.0, 360.0);
        let (lead, w) = search_box_layout(cramped, 140.0, 70.0, (240.0, 460.0), None, true);
        assert_eq!(lead, 0.0);
        assert_eq!(w, 240.0);
    }

    /// With a capsule theme on a very wide window, the centered search box centers within the
    /// capsule and stays inside its right edge.
    #[test]
    fn centered_search_box_stays_within_capsule() {
        let row = egui::Rangef::new(28.0, 1828.0);
        let left_edge = 168.0;
        let (lead, w) = search_box_layout(row, left_edge, 70.0, (240.0, 460.0), Some(1400.0), true);
        let box_left = left_edge + lead;
        assert_eq!(w, 460.0);
        // Capsule spans 28..=1428, midpoint 728.
        assert_eq!(box_left + w * 0.5, 728.0);
        assert!(box_left + w <= row.min + 1400.0 - 16.0);
    }
}

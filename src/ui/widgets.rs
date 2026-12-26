//! Reusable, hand-painted widgets. Everything custom-painted gets an accessible name
//! (`named`), so screen readers and UI Automation can see and invoke it.

use egui::{Align2, Color32, CornerRadius, Pos2, Rect, Response, Sense, Ui, Vec2, pos2, vec2};

use crate::model::{Thumb, pick_thumb};
use crate::theme;

pub fn named(resp: Response, name: &str) -> Response {
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    resp
}

/// `on_hover_text`, but beside the widget, not under it: on the collapsed rail, a tip under
/// an item covers the next one.
pub fn side_tip(resp: Response, text: &str) -> Response {
    let mut tip = egui::containers::Tooltip::for_enabled(&resp);
    tip.popup = tip.popup.align(egui::RectAlign::RIGHT);
    tip.show(|ui| {
        ui.set_max_width(ui.spacing().tooltip_width);
        ui.label(text);
    });
    resp
}

/// Single-line text truncated with an ellipsis to `width`. Right-to-left text is put in
/// display order (`bidi`), and cut at its end (the left) when it doesn't fit.
pub fn galley(ui: &Ui, text: &str, font: egui::FontId, color: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    galley_based(ui, text, font, color, width, None)
}

/// The interface's own text reads its language's way, whatever a sentence starts with.
pub fn ui_base() -> Option<bool> {
    crate::i18n::rtl().then_some(true)
}

/// [`galley`], read right to left or not as `base` says (`None`: by its first letter
/// with a direction; see [`crate::bidi::job_based`]).
pub fn galley_based(ui: &Ui, text: &str, font: egui::FontId, color: Color32, width: f32, base: Option<bool>) -> std::sync::Arc<egui::Galley> {
    let width = width.max(10.0);
    let rtl = base.unwrap_or_else(|| crate::bidi::rtl_base(text));
    let mut job = if !crate::bidi::has_rtl(text) {
        egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color)
    } else if rtl {
        crate::bidi::job_based(&rtl_fit(ui, text, &font, width), font, color, Some(true))
    } else {
        crate::bidi::job_based(text, font, color, Some(false))
    };
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    ui.fonts_mut(|f| f.layout_job(job))
}

/// Right-to-left `text`, shortened at its logical end with "…" until it fits `width`
/// (egui would cut the right side, the start of the line).
fn rtl_fit(ui: &Ui, text: &str, font: &egui::FontId, width: f32) -> String {
    let fits = |s: &str| ui.fonts_mut(|f| f.layout_job(crate::bidi::job(s, font.clone(), Color32::WHITE)).size().x) <= width;
    if fits(text) {
        return text.to_owned();
    }
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let cut = |n: usize| format!("{}…", text[..chars.get(n).map_or(text.len(), |c| c.0)].trim_end());
    // The most characters that fit with the ellipsis.
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if fits(&cut(mid)) { lo = mid } else { hi = mid - 1 }
    }
    cut(lo)
}

/// [`galley_wrapped`], read right to left or not as `base` says (see [`galley_based`]).
pub fn galley_wrapped_based(
    ui: &Ui,
    text: &str,
    font: egui::FontId,
    color: Color32,
    width: f32,
    rows: usize,
    base: Option<bool>,
) -> std::sync::Arc<egui::Galley> {
    let width = width.max(10.0);
    if !crate::bidi::has_rtl(text) {
        let mut job = egui::text::LayoutJob::simple(text.to_owned(), font, color, width);
        job.wrap.max_rows = rows;
        job.wrap.break_anywhere = false;
        job.wrap.overflow_character = Some('…');
        return ui.fonts_mut(|f| f.layout_job(job));
    }
    // Wrapped in reading order, then each row put in display order on its own (ordering
    // the whole text first would start the first row with the end of the sentence). The
    // rows are worked out here by measuring: a shaped row's glyphs don't count its
    // letters (لا is two letters in one glyph), so cutting the text by them split words.
    let measure = |s: &str| ui.fonts_mut(|f| f.layout_no_wrap(s.to_owned(), font.clone(), Color32::WHITE).size().x);
    let rows_text = wrap_rows(text, width, rows, measure);
    let rtl = base.unwrap_or_else(|| crate::bidi::rtl_base(text));
    ui.fonts_mut(|f| f.layout_job(crate::bidi::job_based(&rows_text.join("\n"), font, color, Some(rtl))))
}

/// `text` in rows no wider than `width` by `measure`, broken between words, at most
/// `rows` of them, the last ending in "…" when there was more. A word wider than a row
/// has one to itself.
fn wrap_rows(text: &str, width: f32, rows: usize, measure: impl Fn(&str) -> f32) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut more = false;
    'lines: for line in text.split('\n') {
        let mut row = String::new();
        for word in line.split(' ').filter(|w| !w.is_empty()) {
            let joined = if row.is_empty() { word.to_owned() } else { format!("{row} {word}") };
            if row.is_empty() || measure(&joined) <= width {
                row = joined;
                continue;
            }
            out.push(std::mem::replace(&mut row, word.to_owned()));
            if out.len() == rows {
                more = true;
                break 'lines;
            }
        }
        out.push(row);
        if out.len() == rows {
            more = text.split('\n').count() > rows;
            break;
        }
    }
    if more && let Some(last) = out.last_mut() {
        let mut words: Vec<&str> = last.split(' ').collect();
        while words.len() > 1 && measure(&format!("{}…", words.join(" "))) > width {
            words.pop();
        }
        *last = format!("{}…", words.join(" "));
    }
    out
}

/// A paragraph of the interface's own text across the width there is, in display
/// order when it has right-to-left letters, and from the right in a right-to-left
/// language. (egui's label would lay its words out left to right.)
pub fn note(ui: &mut Ui, text: &str, font: egui::FontId, color: Color32) -> Response {
    if !crate::bidi::has_rtl(text) {
        // Wrapped in a horizontal row too, where egui would let it run past the edge.
        return ui.add(egui::Label::new(egui::RichText::new(text).font(font).color(color)).wrap());
    }
    let w = ui.available_width();
    let g = galley_wrapped_based(ui, text, font, color, w, usize::MAX, ui_base());
    let (rect, resp) = ui.allocate_exact_size(vec2(w, g.size().y), Sense::hover());
    let x = if crate::i18n::rtl() { rect.right() - g.size().x } else { rect.left() };
    ui.painter().galley(pos2(x, rect.top()), g, color);
    resp
}

/// The interface's own short text as a label's or a hint's, in display order (see
/// [`note`]).
pub fn ui_text(text: &str, font: egui::FontId, color: Color32) -> egui::WidgetText {
    if !crate::bidi::has_rtl(text) {
        return egui::RichText::new(text).font(font).color(color).into();
    }
    crate::bidi::job_based(text, font, color, ui_base()).into()
}

/// Whether `g` was cut short with an ellipsis compared to `text` (covering both egui's
/// LTR wrapping and our RTL truncation helpers).
pub fn is_elided(g: &egui::Galley, text: &str) -> bool {
    if g.elided {
        return true;
    }
    let Some(last) = g.text().lines().last() else { return false };
    let orig_last = text.lines().last().unwrap_or(text);
    (last.starts_with('…') && !orig_last.starts_with('…')) || (last.ends_with('…') && !orig_last.ends_with('…'))
}

/// Show `text` in a hover tooltip when `g` was truncated to fit `rect`.
/// Uses `Sense::hover()` so parent rows, cards, and buttons keep their click and hover
/// states, and works on disabled widgets too (such as disabled settings rows).
pub fn tip_if_elided(ui: &Ui, rect: Rect, g: &egui::Galley, text: &str) {
    if is_elided(g, text) {
        tip_full_text(ui, rect, text);
    }
}

/// Paints `g` at `pos`, with `text` in a hover tooltip when `g` was cut short.
pub fn galley_tipped(ui: &Ui, pos: Pos2, g: std::sync::Arc<egui::Galley>, color: Color32, text: &str) {
    ui.painter().galley(pos, g.clone(), color);
    tip_if_elided(ui, Rect::from_min_size(pos, g.size()), &g, text);
}

fn tip_full_text(ui: &Ui, rect: Rect, text: &str) {
    if text.is_empty() || ui.is_sizing_pass() {
        return;
    }
    let id = ui.scope_id().with(("elided-tip", text, rect.left() as i32, rect.top() as i32));
    let resp = ui.interact(rect, id, Sense::hover());
    if resp.enabled() {
        resp.on_hover_text(text);
    } else {
        resp.on_disabled_hover_text(text);
    }
}

/// Paints single-line truncated text and returns its bounds and whether it was elided,
/// without registering a hover widget (for callers that place a clickable widget over it).
pub fn text_at_elided(ui: &Ui, pos: Pos2, text: &str, font: egui::FontId, color: Color32, width: f32) -> (Rect, bool) {
    let g = galley(ui, text, font, color, width);
    let rect = Rect::from_min_size(pos, g.size());
    let elided = is_elided(&g, text);
    ui.painter().galley(pos, g, color);
    (rect, elided)
}

pub fn text_at(ui: &Ui, pos: Pos2, text: &str, font: egui::FontId, color: Color32, width: f32) -> Rect {
    let (rect, elided) = text_at_elided(ui, pos, text, font, color, width);
    if elided && color.a() >= 16 {
        tip_full_text(ui, rect, text);
    }
    rect
}

pub fn icon_at(ui: &Ui, center: Pos2, glyph: char, size: f32, color: Color32) {
    // A theme's own icon for it. Most have none.
    if !crate::preset::active().app.icons.is_empty() && super::vector::name_of(glyph).is_some_and(|name| super::vector::paint(ui, name, center, size * 1.1, color)) {
        return;
    }
    if let Some(d) = super::vector::outline(glyph) {
        return super::vector::lucide(ui, d, center, size + 1.0, color);
    }
    // Centred on the drawn shape: egui places these glyphs flush left in their box
    // (dropping the font's side bearing) and a little high, so box-centring is off.
    let g = ui.painter().layout_no_wrap(glyph.to_string(), theme::icon_font(size), color);
    let ink = g.mesh_bounds;
    let pos = if ink.is_positive() { center - ink.center().to_vec2() } else { center - g.size() / 2.0 };
    // Play is a triangle: centred on its box, its weight sits left. Centre its centroid.
    let pos = if glyph == theme::icon::PLAY { pos + vec2(0.083 * size, 0.0) } else { pos };
    ui.painter().galley(pos, g, color);
}

/// What shows something's on its way: a spinner, or in some themes a shape morphing.
pub fn loader(ui: &mut Ui) {
    if !crate::preset::active().app.morph_loader {
        ui.spinner();
        return;
    }
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(ui.spacing().interact_size.y), Sense::hover());
    let t = ui.input(|i| i.time) as f32;
    let c = rect.center();
    let r = rect.width() * 0.46;
    // Lobes coming and going as it turns: 3, 5, 8, ...
    const SHAPES: [f32; 4] = [3.0, 5.0, 8.0, 12.0];
    let phase = t * 0.8;
    let (a, b) = (SHAPES[phase as usize % 4], SHAPES[(phase as usize + 1) % 4]);
    let k = theme::ease_in_out(phase.fract());
    let color = ui.ctx().data(|d| d.get_temp::<Color32>(egui::Id::unique("accent"))).unwrap_or(theme::RED);
    let pts: Vec<Pos2> = (0..64).map(|i| {
        let ang = i as f32 / 64.0 * std::f32::consts::TAU;
        let wave = |n: f32| (ang * n + t).cos() * 0.14;
        let rr = r * (0.82 + wave(a) * (1.0 - k) + wave(b) * k);
        c + vec2((ang + t * 0.5).cos(), (ang + t * 0.5).sin()) * rr
    }).collect();
    ui.painter().add(egui::Shape::convex_polygon(pts, color, egui::Stroke::NONE));
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
}

/// The theme's ring on what has keyboard focus.
pub fn focus_ring(ui: &Ui, resp: &Response, rect: Rect, radius: f32) {
    let Some(f) = crate::preset::active().app.controls.focus.as_ref() else { return };
    if !resp.has_focus() {
        return;
    }
    let accent = ui.ctx().data(|d| d.get_temp::<Color32>(egui::Id::unique("accent"))).unwrap_or(theme::RED);
    let c = crate::preset::paint(&f.color, accent);
    let outer = rect.expand(f.px + f.inner_px);
    ui.painter().rect_stroke(outer, radius + f.px + f.inner_px, egui::Stroke::new(f.px, c), egui::StrokeKind::Inside);
    if f.inner_px > 0.0 {
        ui.painter().rect_stroke(rect.expand(f.inner_px), radius + f.inner_px, egui::Stroke::new(f.inner_px, Color32::BLACK), egui::StrokeKind::Inside);
    }
}

/// A rounded rect in the theme's corners: a squircle where it has them.
pub fn fill_rounded(ui: &Ui, rect: Rect, radius: f32, fill: Color32) {
    if crate::preset::active().app.squircle && radius >= 4.0 {
        ui.painter().add(egui::Shape::convex_polygon(squircle(rect, radius), fill, egui::Stroke::NONE));
    } else {
        ui.painter().rect_filled(rect, radius, fill);
    }
}

/// The outline of `rect` with `corner-shape: superellipse(2)` corners of `r`.
pub fn squircle(rect: Rect, r: f32) -> Vec<Pos2> {
    const STEPS: usize = 10;
    let r = r.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let mut pts = Vec::with_capacity((STEPS + 1) * 4);
    let corners = [(rect.right() - r, rect.top() + r, 1.0, -1.0, false), (rect.right() - r, rect.bottom() - r, 1.0, 1.0, true), (rect.left() + r, rect.bottom() - r, -1.0, 1.0, false), (rect.left() + r, rect.top() + r, -1.0, -1.0, true)];
    for (cx, cy, sx, sy, flip) in corners {
        for i in 0..=STEPS {
            let a = i as f32 / STEPS as f32 * std::f32::consts::FRAC_PI_2;
            let a = if flip { std::f32::consts::FRAC_PI_2 - a } else { a };
            // |x|^4 + |y|^4 = 1: going around, x from 0 to 1 at the top right.
            // `cos` of a quarter turn comes out a hair below zero, and its root isn't a number.
            let (x, y) = (a.sin().max(0.0).sqrt(), a.cos().max(0.0).sqrt());
            pts.push(pos2(cx + sx * x * r, cy + sy * y * r));
        }
    }
    pts
}

/// Circular icon button with an animated hover halo.
pub fn icon_button(ui: &mut Ui, glyph: char, size: f32, name: &str, active: bool) -> Response {
    icon_button_turning(ui, glyph, size, name, active, None)
}

/// `icon_button` that grows and turns on hover: `[scale, degrees]`.
pub fn icon_button_turning(ui: &mut Ui, glyph: char, size: f32, name: &str, active: bool, hover: Option<[f32; 2]>) -> Response {
    let d = size + 16.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(d), Sense::click());
    let resp = named(resp, name).on_hover_text(name).on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
    let c = &crate::preset::active().app.controls;
    let turned = hover.map_or(0.0, |_| theme::anim_bool(ui.ctx(), resp.id.with("turn"), resp.hovered(), 0.3));
    let [grow, degrees] = hover.map_or([1.0, 0.0], |[s, a]| [1.0 + (s - 1.0) * turned, a * turned]);
    if h > 0.0 {
        ui.painter().circle_filled(rect.center(), d / 2.0 * grow, theme::glass(0.10 * h));
        if c.ghost_outline.max(c.hover_border) > 0.0 {
            ui.painter().circle_stroke(rect.center(), d / 2.0 * grow, egui::Stroke::new(1.0, theme::glass(c.ghost_outline.max(c.hover_border) * h)));
        }
    }
    if c.press_fill > 0.0 && resp.is_pointer_button_down_on() {
        ui.painter().circle_filled(rect.center(), d / 2.0, theme::glass(c.press_fill));
    }
    focus_ring(ui, &resp, rect, d / 2.0);
    let color = if active { theme::text() } else { theme::lerp_color(theme::with_alpha(theme::text_dim(), c.idle_alpha.clamp(0.5, 1.0)), theme::text(), h) };
    let press = if resp.is_pointer_button_down_on() { c.press_scale } else { 1.0 + (c.hover_scale - 1.0) * h };
    if degrees != 0.0 {
        icon_turned(ui, rect.center(), glyph, size * press * grow, color, degrees);
    } else {
        icon_at(ui, rect.center(), glyph, size * press * grow, color);
    }
    resp
}

/// A font icon turned about its middle.
pub fn icon_turned(ui: &Ui, center: Pos2, glyph: char, size: f32, color: Color32, degrees: f32) {
    let g = ui.painter().layout_no_wrap(glyph.to_string(), theme::icon_font(size), color);
    let ink = if g.mesh_bounds.is_positive() { g.mesh_bounds.center().to_vec2() } else { g.size() / 2.0 };
    let angle = degrees.to_radians();
    // Text turns about the corner it's placed by.
    let pos = center - egui::emath::Rot2::from_angle(angle) * ink;
    ui.painter().add(egui::epaint::TextShape::new(pos, g, color).with_angle(angle));
}

/// Rounded pill button. `primary` = white with dark text (YouTube Music's Play button).
pub fn pill(ui: &mut Ui, label: &str, glyph: Option<char>, primary: bool) -> Response {
    pill_button(ui, label, glyph, primary, 0.0)
}

/// How wide `pill` draws this label, for centering a row of them.
pub fn pill_width(ui: &Ui, label: &str, glyph: Option<char>) -> f32 {
    let text = galley(ui, label, theme::semibold(14.0), Color32::PLACEHOLDER, f32::INFINITY);
    text.size().x + if glyph.is_some() { 24.0 } else { 0.0 } + 36.0
}

fn pill_button(ui: &mut Ui, label: &str, glyph: Option<char>, primary: bool, least: f32) -> Response {
    // Laid out once; the colour is given when it's painted.
    let text = galley(ui, label, theme::semibold(14.0), Color32::PLACEHOLDER, f32::INFINITY);
    let content = pill_width(ui, label, glyph);
    let width = content.max(least);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 38.0), Sense::click());
    let resp = named(resp, label).on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
    let c = &crate::preset::active().app.controls;
    let accent = ui.ctx().data(|d| d.get_temp::<Color32>(egui::Id::unique("accent"))).unwrap_or(theme::RED);
    let (fill, fg) = if primary && c.accent_primary {
        (theme::lerp_color(accent, Color32::WHITE, 0.12 * h), theme::on_fill(accent))
    } else if primary {
        if theme::light() { (theme::lerp_color(theme::text(), Color32::BLACK, h), Color32::WHITE) } else { (theme::lerp_color(Color32::from_gray(240), Color32::WHITE, h), Color32::from_gray(12)) }
    } else {
        (theme::glass(c.button_fill + c.button_hover * h), theme::text())
    };
    let r = rect.shrink(if resp.is_pointer_button_down_on() { (1.0 - c.press_scale) * 10.0 } else { 0.0 });
    if let Some([y, blur, a]) = c.shadow {
        soft_shadow(ui, r.translate(vec2(0.0, y)), 19.0, blur, a);
    }
    ui.painter().rect_filled(r, 19.0, fill);
    if c.press_fill > 0.0 && !primary && resp.is_pointer_button_down_on() {
        ui.painter().rect_filled(r, 19.0, theme::glass(c.press_fill));
    }
    let edge = c.ghost_outline + c.hover_border * h;
    if edge > 0.0 && !primary {
        ui.painter().rect_stroke(r, 19.0, egui::Stroke::new(1.0, theme::glass(edge)), egui::StrokeKind::Inside);
    }
    focus_ring(ui, &resp, r, 19.0);
    let mut x = r.left() + 18.0 + (width - content) / 2.0;
    if let Some(g) = glyph {
        icon_at(ui, pos2(x + 8.0, r.center().y), g, 17.0, fg);
        x += 24.0;
    }
    ui.painter().galley(pos2(x, r.center().y - text.size().y / 2.0), text, fg);
    resp
}

/// The size to fetch an image at for `px` pixels: rounded up to a few fixed steps, so
/// resizing the window doesn't fetch a new size every frame and small covers (rows,
/// sidebar, player bar) share one download.
fn fetch_px(px: u32) -> u32 {
    const STEPS: [u32; 9] = [60, 120, 180, 240, 360, 544, 720, 960, 1200];
    STEPS.into_iter().find(|&s| s >= px).unwrap_or(1200)
}

/// The cover URL to paint at `px`: that size once it has loaded, else the size shown
/// last for the same cover. A cover that changes size (going full screen, resizing the
/// window) keeps showing instead of blanking until the new size arrives, or for good
/// if that download fails.
fn steady_url(ctx: &egui::Context, base: &str, px: u32) -> String {
    let want = crate::model::sized_for(base, px, true);
    let id = egui::Id::unique(("cover-shown", base));
    let ready = matches!(egui::Image::new(want.as_str()).load_for_size(ctx, Vec2::splat(px as f32)), Ok(egui::load::TexturePoll::Ready { .. }));
    if ready {
        ctx.data_mut(|d| d.insert_temp(id, px));
        return want;
    }
    match ctx.data(|d| d.get_temp::<u32>(id)) {
        Some(shown) if shown != px => crate::model::sized_for(base, shown, true),
        _ => want,
    }
}

/// The 10 seconds back or on button: an arrow turning round a 10.
pub fn skip_button(ui: &mut Ui, back: bool, size: f32) -> Response {
    /// Lucide 0.460's rotate-ccw and rotate-cw (ISC, as the icon font).
    const BACK: &str = "M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8M3 3v5h5";
    const ON: &str = "M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8M21 3v5h-5";
    let name = if back { crate::tr!("video-back-10") } else { crate::tr!("video-on-10") };
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size + 16.0), Sense::click());
    let resp = named(resp, name).on_hover_text(name).on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
    if h > 0.0 {
        ui.painter().circle_filled(rect.center(), rect.width() / 2.0, theme::glass(0.1 * h));
    }
    let color = theme::lerp_color(theme::text_dim(), theme::text(), h);
    super::vector::lucide(ui, if back { BACK } else { ON }, rect.center(), size, color);
    ui.painter().text(rect.center() + vec2(0.0, size * 0.03), Align2::CENTER_CENTER, "10", theme::bold(size * 0.36), color);
    focus_ring(ui, &resp, rect, rect.width() / 2.0);
    resp
}

/// The note on a thumbnail's empty panel when there's no picture to draw.
fn thumb_note(ui: &Ui, rect: Rect) {
    play_triangle(ui, rect.center(), (rect.width().min(rect.height()) * 0.16).min(28.0), theme::text_faint());
}

/// Whether a thumbnail drawn `px` across needs YouTube's largest one rather than `t`. By the
/// width alone, as all of it shows.
fn wants_bigger(px: u32, t: &Thumb) -> bool {
    px > t.width
}

/// A video's thumbnail in a 16:9 rect, fetched at `px` wide, with a placeholder underneath;
/// false when there's none to show. A thumbnail that animates in size must ask for one fixed
/// size: every new size is a new download, blank until it arrives.
pub fn paint_thumb(ui: &Ui, rect: Rect, thumbs: &[Thumb], radius: f32, px: u32) -> bool {
    if !ui.is_rect_visible(rect) {
        return true;
    }
    let px = fetch_px(px);
    ui.painter().rect_filled(rect, radius, theme::glass_panel(0.07));
    let Some(t) = pick_thumb(thumbs, px.min(544)) else {
        thumb_note(ui, rect);
        return false;
    };
    let url = steady_url(ui.ctx(), &t.url, px);
    // By the loaded picture's own size, so it's never stretched.
    let shown = remote_shown_with(ui, &url, rect, radius, Color32::WHITE, |size| Thumb::wide_uv_for(size.x.round() as u32, size.y.round() as u32));
    if wants_bigger(px, t)
        && let Some(big) = crate::model::ytimg_max(&t.url)
    {
        paint_when_ready(ui, &big, rect, radius, Thumb::wide_uv_for(1280, 720));
    }
    shown
}

/// `url` over what's painted at `rect`, once it has loaded: nothing meanwhile, nor if it
/// fails, so what's under it shows.
pub fn paint_when_ready(ui: &Ui, url: &str, rect: Rect, radius: f32, uv: Rect) {
    if matches!(egui::Image::new(url).load_for_size(ui.ctx(), rect.size()), Ok(egui::load::TexturePoll::Ready { .. })) {
        paint_remote(ui, url, rect, radius, uv, Color32::WHITE);
    }
}

/// Paints a menu's look (frost, fill, edge and shadow) on `rect`, for a small popup that
/// opens on hover and so can't be a [`menu_popup`]. `opacity` is what `ui` fades in by.
pub(super) fn menu_panel(ui: &Ui, rect: Rect, radius: f32, opacity: f32) {
    if let Some(look) = crate::preset::active().app.glass.menu {
        crate::shader::frost(ui.painter(), rect, crate::shader::Frost { look, radius, opacity, fade: 0.0 });
    }
    let frame = theme::menu_frame(ui.style()).inner_margin(0).corner_radius(radius);
    // egui paints a frame's edge around what it's given.
    ui.painter().add(frame.paint(rect.shrink(frame.stroke.width)));
}

/// Frosts behind an open popup and lets it pop in, as the theme has it.
fn popup_extras(ctx: &egui::Context, id: egui::Id, open: bool) {
    let opened = id.with("opened");
    if !open {
        ctx.data_mut(|d| d.remove::<f64>(opened));
        return;
    }
    let look = &crate::preset::active().app;
    let now = ctx.input(|i| i.time);
    let since = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(opened, || now));
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("menu-opened"), since));
    // Off: the menu is open at full size from its first frame.
    let since = if theme::anim_off() { f64::NEG_INFINITY } else { since };
    if look.menu_look.item_slide > 0.0 && now - since < theme::secs(0.2) {
        ctx.request_repaint();
    }
    let scale = match look.menu_look.pop {
        Some([from, secs]) => {
            let t = ((now - since) as f32 / theme::secs(f64::from(secs.max(0.01))) as f32).clamp(0.0, 1.0);
            if t < 1.0 {
                ctx.request_repaint();
            }
            egui::lerp(from..=1.0, theme::ease_out(t))
        }
        None => 1.0,
    };
    let Some(rect) = ctx.memory(|m| m.area_rect(id)) else { return };
    // Set every frame, so the zoom's last frame leaves the menu at full size.
    let c = rect.center().to_vec2();
    let layer = egui::LayerId::new(egui::Order::Foreground, id);
    ctx.set_transform_layer(layer, egui::emath::TSTransform::from_translation(c) * egui::emath::TSTransform::from_scaling(scale) * egui::emath::TSTransform::from_translation(-c));
    if let Some(glass) = look.glass.menu {
        // In the menu's own layer, before its frame, so it frosts all that's under the menu
        // and zooms with it. A layer of its own fell under Settings' sheet once the menu had
        // been closed, and the sheet's rows showed sharp through the menu (#727).
        let radius = ctx.global_style().visuals.menu_corner_radius.nw as f32;
        crate::shader::frost(&ctx.layer_painter(layer), rect, crate::shader::Frost { look: glass, radius, opacity: 1.0, fade: 0.0 });
    }
}

/// Frost behind an open dialog, and the line along its bottom if the theme has only that.
/// `id` is the dialog's `Order::Foreground` area, and this runs before the area is shown.
pub fn modal_extras(ctx: &egui::Context, id: egui::Id) {
    let look = &crate::preset::active().app;
    let Some(rect) = ctx.memory(|m| m.area_rect(id)) else { return };
    if let Some(glass) = look.glass.dialog {
        // In the dialog's own layer, before its frame, as a menu's. A layer of its own fell
        // under Settings' sheet once the dialog had been closed, and the sheet's rows showed
        // sharp through it (#727).
        let layer = egui::LayerId::new(egui::Order::Foreground, id);
        crate::shader::frost(&ctx.layer_painter(layer), rect, crate::shader::Frost { look: glass, radius: theme::menu_radius() as f32, opacity: 1.0, fade: 0.0 });
    }
    if look.dialog_bottom_line {
        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("dialog-line")));
        p.hline(rect.x_range(), rect.bottom(), egui::Stroke::new(1.0, theme::glass(look.menu_border.max(0.2))));
    }
}

/// A button's menu, in the theme's look.
pub fn menu_popup<'a>(resp: &Response) -> egui::Popup<'a> {
    let id = egui::Popup::default_response_id(resp);
    popup_extras(&resp.ctx, id, egui::Popup::is_id_open(&resp.ctx, id));
    egui::Popup::menu(resp).frame(theme::menu_frame(&resp.ctx.global_style()))
}

/// A menu that a right-click anywhere on `resp` opens at the pointer, even over the
/// buttons and links inside it, which take the click themselves. Any other click on
/// it closes the menu.
pub fn right_click_menu<'a>(resp: &Response) -> egui::Popup<'a> {
    menu_popup(resp)
        .open_memory(if resp.container_secondary_clicked() {
            Some(egui::SetOpenCommand::Bool(true))
        } else if resp.container_clicked() {
            Some(egui::SetOpenCommand::Bool(false))
        } else {
            None
        })
        .at_pointer_fixed()
}

/// A menu's row, with its icon: whether it was picked, which closes the menu.
pub fn menu_action(ui: &mut Ui, glyph: char, label: &str) -> bool {
    let m = crate::preset::active().app.menu_look;
    let text = ui.painter().layout_no_wrap(label.to_owned(), theme::regular(14.0), theme::text());
    // The label after its icon (or before it, on the right), with room at the end, and as
    // far as the slides below move it: what the menu must be wide enough for.
    let need = text.size().x + if m.icon_right { 52.0 } else { 56.0 } + m.item_slide.max(0.0) + m.row_slide.max(0.0);
    let (id, pass) = (widest_id(ui), ui.ctx().cumulative_pass_nr());
    ui.ctx().data_mut(|d| {
        let widest = d.get_temp_mut_or_default::<(u64, f32)>(id);
        *widest = (pass, if widest.0 == pass { widest.1.max(need) } else { need });
    });
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width().max(need), m.row_px.max(26.0)), Sense::click());
    let response = named(response, label).on_hover_cursor(egui::CursorIcon::PointingHand);
    let lit = response.hovered();
    if lit {
        ui.painter().rect_filled(rect, theme::menu_row_radius(), theme::glass(m.hover));
    }
    if m.separator > 0.0 {
        ui.painter().hline(rect.x_range(), rect.bottom() + ui.spacing().item_spacing.y / 2.0, egui::Stroke::new(1.0, theme::glass(m.separator)));
    }
    let color = if lit { theme::text() } else { theme::text_dim() };
    // Rows slide in as the menu opens.
    let slide = if m.item_slide > 0.0 && !theme::anim_off() {
        let since = ui.ctx().input(|i| i.time) - ui.ctx().data(|d| d.get_temp::<f64>(egui::Id::unique("menu-opened"))).unwrap_or(0.0);
        m.item_slide * (1.0 - theme::ease_out(since as f32 / theme::secs(0.2) as f32))
    } else {
        0.0
    };
    let slide = slide + if m.row_slide > 0.0 { m.row_slide * theme::anim_bool(ui.ctx(), response.id.with("slide"), response.hovered(), 0.12) } else { 0.0 };
    let (icon_x, text_x) = if m.icon_right { (rect.right() - 19.0 + slide, rect.left() + 12.0 + slide) } else { (rect.left() + 19.0 + slide, rect.left() + 40.0 + slide) };
    icon_at(ui, pos2(icon_x, rect.center().y), glyph, 16.0, color);
    ui.painter().galley(pos2(text_x, rect.center().y - text.size().y / 2.0), text, theme::text());
    if response.clicked() {
        ui.close();
    }
    response.clicked()
}

/// Sets up a menu or dropdown: `width` wide, or as wide as its widest row
/// needs (a translation can run longer than the English the width was
/// picked for), with a small gap between rows so two highlights (picked and hovered)
/// never run together.
pub fn menu_body(ui: &mut Ui, width: f32) {
    // A menu's first frame is egui's invisible sizing pass: there the rows widen the menu
    // themselves, so it is placed at its full width before it shows. After that, it takes
    // the widest the rows asked for in the frame before.
    let widest = if ui.is_sizing_pass() { 0.0 } else { ui.ctx().data(|d| d.get_temp::<(u64, f32)>(widest_id(ui))).map_or(0.0, |(_, w)| w) };
    ui.set_width(width.max(widest));
    ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
}

/// Where a menu's rows keep the widest of them in a frame, and which frame: under the
/// menu's own layer, as each popup has one.
fn widest_id(ui: &Ui) -> egui::Id {
    ui.layer_id().id.with("menu-widest")
}

/// Soft drop shadow under a rounded rect (e.g. artwork).
pub fn soft_shadow(ui: &Ui, rect: Rect, radius: f32, blur: f32, alpha: f32) {
    shadow_dropped(ui, rect, radius, blur, alpha, (blur * 0.35) as i8);
}

fn shadow_dropped(ui: &Ui, rect: Rect, radius: f32, blur: f32, alpha: f32, drop: i8) {
    let s = egui::epaint::Shadow { offset: [0, drop], blur: blur as u8, spread: 0, color: theme::shade(alpha) };
    ui.painter().add(s.as_shape(rect, CornerRadius::same(radius as u8)));
}

/// A play triangle `r` tall each way from `center`, with its centroid (not its box) there,
/// so in a round button it looks centred rather than leaning left.
pub fn play_triangle(ui: &Ui, center: Pos2, r: f32, color: Color32) {
    let pts = vec![
        center + vec2(-r * 0.6 + r / 15.0, -r),
        center + vec2(r + r / 15.0, 0.0),
        center + vec2(-r * 0.6 + r / 15.0, r),
    ];
    ui.painter().add(egui::Shape::convex_polygon(pts, color, egui::Stroke::NONE));
}

pub fn pause_bars(ui: &Ui, center: Pos2, r: f32, color: Color32) {
    for dx in [-r * 0.45, r * 0.45] {
        let bar = Rect::from_center_size(center + vec2(dx, 0.0), vec2(r * 0.42, r * 1.7));
        ui.painter().rect_filled(bar, 1.5, color);
    }
}

/// `s` with every digit centred in a cell as wide as the widest digit, so a running time
/// keeps its width and doesn't shuffle sideways each second (egui can't ask the font for
/// its tabular figures). Everything else keeps its own width.
pub fn time_galley(ui: &Ui, s: &str, font: egui::FontId, color: Color32) -> std::sync::Arc<egui::Galley> {
    use egui::text::{LayoutJob, TextFormat};
    // The exact advance, not the galley's rounded-out size.
    let advance = |g: &egui::Galley| g.rows.first().map_or(0.0, |r| r.row.size.x);
    let width_of = |c: char| advance(&ui.painter().layout_no_wrap(c.to_string(), font.clone(), color));
    let widths: [f32; 10] = std::array::from_fn(|d| width_of(char::from(b'0' + d as u8)));
    let cell = widths.iter().copied().fold(0.0, f32::max);
    let format = TextFormat::simple(font.clone(), color);
    let mut job = LayoutJob::default();
    // The space each digit leaves after itself, given to whatever comes next.
    let mut carry = 0.0;
    // What the whole should measure: the same for every time of the same shape.
    let mut target = 0.0;
    let mut buf = [0u8; 4];
    for c in s.chars() {
        let pad = c.to_digit(10).map_or(0.0, |d| cell - widths[d as usize]);
        target += if c.is_ascii_digit() { cell } else { width_of(c) };
        job.append(c.encode_utf8(&mut buf), carry + pad / 2.0, format.clone());
        carry = pad / 2.0;
    }
    // The last digit's trailing half, so the width doesn't hang on which digit ends it.
    job.append("", carry, format);
    let g = ui.fonts_mut(|f| f.layout_job(job.clone()));
    // Glyph advances are snapped, so the sum can be a hair off: make it up at the end.
    let off = target - advance(&g);
    if off.abs() < 1e-3 {
        return g;
    }
    if let Some(last) = job.sections.last_mut() {
        last.leading_space = (last.leading_space + off).max(0.0);
    }
    ui.fonts_mut(|f| f.layout_job(job))
}

/// A running time `g` painted at `at` that's a button too (on `hit`): a click swaps the
/// song's length for the time left and back (`left`). Its own target, over the player
/// bar's click for now playing; brighter while hovered or focused.
pub fn time_toggle(ui: &Ui, hit: Rect, at: Pos2, g: std::sync::Arc<egui::Galley>, [rest, hover]: [Color32; 2], left: &mut bool) {
    let name = if *left { tr!("player-time-show-length", time = g.text()) } else { tr!("player-time-show-left", time = g.text()) };
    let resp = named(ui.interact(hit, ui.scope_id().with("time-toggle"), Sense::click()), &name).on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.clicked() {
        *left = !*left;
    }
    let ring = Rect::from_min_size(at, g.size()).expand(2.0);
    focus_ring(ui, &resp, ring, 4.0);
    // Themes without a focus ring still show where focus is, white text over video included.
    if resp.has_focus() && crate::preset::active().app.controls.focus.is_none() {
        ui.painter().rect_stroke(ring, 4.0, egui::Stroke::new(1.0, hover), egui::StrokeKind::Outside);
    }
    let lit = resp.hovered() || resp.has_focus();
    ui.painter().galley_with_override_text_color(at, g, if lit { hover } else { rest });
}

/// `rect` (a seek bar's time tip) moved as needed to stay 2 px inside the window.
pub fn keep_in_window(ui: &Ui, rect: Rect) -> Rect {
    let win = ui.ctx().content_rect().shrink(2.0);
    let shift = (win.min - rect.min).max(egui::Vec2::ZERO) + (win.max - rect.max).min(egui::Vec2::ZERO);
    rect.translate(shift)
}

/// The skeleton's light band sweeping across `r`, for anything still loading.
pub fn shimmer_band(ui: &Ui, r: Rect, radius: f32, time: f64) {
    let phase = ((time * 0.8) % 1.6) as f32 - 0.3;
    let x = r.left() + (r.width() + 400.0) * phase - 200.0;
    let band = Rect::from_min_max(pos2((x - 120.0).max(r.left()), r.top()), pos2((x + 120.0).min(r.right()), r.bottom()));
    if band.width() > 0.0 {
        ui.painter().rect_filled(band, radius, theme::glass_panel(0.04));
    }
}

/// Paint a remote image into `rect`: the skeleton's shimmer while it downloads (not
/// egui's spinner), then a quick fade-in. One already loaded just shows.
pub fn paint_remote(ui: &Ui, url: &str, rect: Rect, radius: f32, uv: Rect, tint: Color32) {
    remote_shown(ui, url, rect, radius, uv, tint);
}

/// A picture filling `rect`, its middle kept and what's over cut off.
pub fn paint_cover(ui: &Ui, url: &str, rect: Rect, radius: f32) {
    remote_shown_with(ui, url, rect, radius, Color32::WHITE, |size| cover_uv(size, rect.size()));
}

fn cover_uv(picture: Vec2, room: Vec2) -> Rect {
    let scale = (room.x / picture.x.max(1.0)).max(room.y / picture.y.max(1.0)).max(f32::EPSILON);
    Rect::from_center_size(pos2(0.5, 0.5), vec2(room.x / (picture.x.max(1.0) * scale), room.y / (picture.y.max(1.0) * scale)))
}

/// [`paint_remote`], false when the image couldn't be had.
fn remote_shown(ui: &Ui, url: &str, rect: Rect, radius: f32, uv: Rect, tint: Color32) -> bool {
    remote_shown_with(ui, url, rect, radius, tint, |_| uv)
}

fn remote_shown_with(ui: &Ui, url: &str, rect: Rect, radius: f32, tint: Color32, uv_for: impl FnOnce(Vec2) -> Rect) -> bool {
    let fade = 0.22 / f64::from(theme::anim_speed());
    let ctx = ui.ctx();
    let now = ctx.input(|i| i.time);
    let id = egui::Id::unique(("img-fade", url));
    match egui::Image::new(url).load_for_size(ctx, rect.size()) {
        Ok(egui::load::TexturePoll::Ready { texture }) => {
            // Fade only what was seen loading; Some(None) = waiting, Some(Some(t)) = fading since t.
            let a = match ctx.data(|d| d.get_temp::<Option<f64>>(id)) {
                Some(Some(t0)) if now - t0 < fade => ((now - t0) / fade) as f32,
                Some(None) => {
                    ctx.data_mut(|d| d.insert_temp(id, Some(now)));
                    0.0
                }
                _ => 1.0,
            };
            if a < 1.0 {
                ctx.request_repaint();
            }
            let uv = uv_for(texture.size);
            paint_texture(ui, texture, rect, radius, uv, tint.gamma_multiply(theme::ease_out(a)));
        }
        Ok(egui::load::TexturePoll::Pending { .. }) => {
            ctx.data_mut(|d| d.insert_temp::<Option<f64>>(id, None));
            shimmer_band(ui, rect, radius, now);
            ctx.request_repaint_after(std::time::Duration::from_millis(66));
        }
        // A failed image keeps its plain placeholder.
        Err(_) => return false,
    }
    true
}

/// A loaded picture into `rect`, its corners rounded the way the theme rounds them.
fn paint_texture(ui: &Ui, texture: egui::load::SizedTexture, rect: Rect, radius: f32, uv: Rect, tint: Color32) {
    if crate::preset::active().app.squircle && radius >= 6.0 {
        paint_squircle_image(ui.painter(), texture.id, rect, radius, uv, tint);
    } else {
        egui::Image::from_texture(texture).uv(uv).corner_radius(CornerRadius::same(radius as u8)).tint(tint).paint_at(ui, rect);
    }
}

/// A picture in a squircle: a fan with a soft edge.
pub fn paint_squircle_image(painter: &egui::Painter, tex: egui::TextureId, rect: Rect, radius: f32, uv: Rect, tint: Color32) {
    if !rect.is_positive() {
        return;
    }
    let pts = squircle(rect, radius);
    let uv_at = |p: Pos2| pos2(egui::remap(p.x, rect.x_range(), uv.x_range()), egui::remap(p.y, rect.y_range(), uv.y_range()));
    let mut mesh = egui::Mesh::with_texture(tex);
    let c = rect.center();
    mesh.vertices.push(egui::epaint::Vertex { pos: c, uv: uv_at(c), color: tint });
    let n = pts.len() as u32;
    let feather = 0.7 / painter.ctx().pixels_per_point();
    for p in &pts {
        mesh.vertices.push(egui::epaint::Vertex { pos: *p, uv: uv_at(*p), color: tint });
    }
    for p in &pts {
        let out = *p + (*p - c).normalized() * feather;
        mesh.vertices.push(egui::epaint::Vertex { pos: out, uv: uv_at(*p), color: Color32::TRANSPARENT });
    }
    for i in 0..n {
        let j = (i + 1) % n;
        mesh.add_triangle(0, 1 + i, 1 + j);
        mesh.add_triangle(1 + i, 1 + n + i, 1 + j);
        mesh.add_triangle(1 + j, 1 + n + i, 1 + n + j);
    }
    painter.add(egui::Shape::mesh(mesh));
}

#[cfg(test)]
mod wrap_tests {
    use super::wrap_rows;

    /// A letter a point: a word's width is its letter count.
    fn width(s: &str) -> f32 {
        s.chars().count() as f32
    }

    #[test]
    fn rows_break_between_whole_words() {
        // لأغنية has a two-letter ligature; a row's text is still whole words.
        let text = "يُطبَّق بدءاً من الأغنية التالية";
        let rows = wrap_rows(text, 14.0, 9, width);
        assert_eq!(rows, ["يُطبَّق بدءاً", "من الأغنية", "التالية"]);
        assert!(rows.iter().all(|r| width(r) <= 14.0));
        assert_eq!(rows.join(" "), text);
    }

    #[test]
    fn too_many_rows_end_in_an_ellipsis() {
        assert_eq!(wrap_rows("one two three four five", 9.0, 2, width), ["one two", "three…"]);
        assert_eq!(wrap_rows("a\nb\nc", 9.0, 2, width), ["a", "b…"]);
        assert_eq!(wrap_rows("a\nb", 9.0, 2, width), ["a", "b"]);
    }

    #[test]
    fn a_long_word_has_a_row_to_itself() {
        assert_eq!(wrap_rows("hi extraordinarily so", 5.0, 9, width), ["hi", "extraordinarily", "so"]);
    }
}

#[cfg(test)]
mod time_tests {
    #[test]
    fn running_times_keep_their_width() {
        let ctx = egui::Context::default();
        // Inter, the app's own font, whose figures are proportional unless asked otherwise.
        let mut fonts = egui::FontDefinitions::default();
        fonts.font_data.insert("inter".into(), std::sync::Arc::new(egui::FontData::from_static(include_bytes!("../../assets/fonts/Inter-Regular.ttf"))));
        fonts.families.insert(egui::FontFamily::Proportional, vec!["inter".into()]);
        ctx.set_fonts(fonts);
        // Nothing paints these frames: their texture uploads are let go on purpose.
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let font = egui::FontId::proportional(13.0);
            let width = |s: &str| super::time_galley(ui, s, font.clone(), egui::Color32::WHITE).rows[0].row.size.x;
            // Inter's 1 is narrower than its 0, so these differ as plain text.
            let plain = |s: &str| ui.painter().layout_no_wrap(s.to_owned(), font.clone(), egui::Color32::WHITE).size().x;
            assert!((plain("1:11") - plain("0:00")).abs() > 0.5);
            for s in ["1:11", "0:00", "2:47", "9:58", "4:44 / 3:21"] {
                let base = if s.len() > 4 { width("0:00 / 0:00") } else { width("0:00") };
                assert!((width(s) - base).abs() < 0.01, "{s}: {} vs {base}", width(s));
            }
        });
        out.textures_delta.clear();
    }

    /// Up next in Arabic, too long for its room beside the window buttons, keeps its start.
    #[test]
    fn right_to_left_text_is_cut_at_its_end() {
        let ctx = egui::Context::default();
        ctx.run_ui(egui::RawInput::default(), |_| {}).textures_delta.clear();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let font = egui::FontId::proportional(20.0);
            let text = "التالي في الانتظار";
            let full = ui.fonts_mut(|f| f.layout_job(crate::bidi::job(text, font.clone(), egui::Color32::WHITE)).size().x);
            let cut = super::rtl_fit(ui, text, &font, full / 2.0);
            assert!(cut.starts_with("التالي") && cut.ends_with('…'), "{cut}");
        });
        out.textures_delta.clear();
    }
}


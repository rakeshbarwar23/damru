//! The sidebar over the video's view: it slides in from the left with its button or S, or as
//! the pointer rests at the window's left edge, and out again by itself.

use egui::{Color32, Pos2, Rect, Sense, pos2, vec2};

use super::{App, pointer_hide, shell, titlebar, watch};
use crate::theme;

/// How near the edge the pointer brings it, points, and after how long, seconds.
const EDGE: f32 = 5.0;
const REST: f64 = 0.16;
/// How far past it the pointer goes before it slides away.
const PAST: f32 = 28.0;

#[derive(Default)]
pub(super) struct Drawer {
    /// Opened with the button: it stays until it's closed.
    pub open: bool,
    /// Brought in by the pointer at the edge.
    peek: bool,
    since: Option<f64>,
    /// The pointer's on the app's mark, which brings it as the edge does.
    pub at_mark: bool,
    /// Where it is, while any of it shows.
    shown: Option<Rect>,
}

impl Drawer {
    pub fn close(&mut self) {
        (self.open, self.peek, self.since) = (false, false, None);
    }

    pub fn toggle(&mut self) {
        let open = !(self.open || self.peek);
        self.close();
        self.open = open;
    }

    pub fn up(&self) -> bool {
        self.open || self.peek
    }

    /// Whether `p` is on it.
    pub fn over(&self, p: Option<Pos2>) -> bool {
        p.zip(self.shown).is_some_and(|(p, r)| r.contains(p))
    }

    /// The pointer at `p` of a window whose left edge is `left`: brings it in or lets it go.
    /// How long until it's worth looking again.
    fn follow(&mut self, p: Option<Pos2>, left: f32, right: f32, now: f64) -> Option<f64> {
        let Some(p) = p else {
            // Out of the window on the way somewhere else.
            (self.peek, self.since) = (false, None);
            return None;
        };
        if self.peek {
            self.peek = p.x < right + PAST;
            return None;
        }
        if p.x > left + EDGE && !self.at_mark {
            self.since = None;
            return None;
        }
        let since = *self.since.get_or_insert(now);
        if now - since < REST {
            return Some(REST - (now - since));
        }
        self.peek = !self.open;
        None
    }
}

/// Over the video's view, whose layer is the one below.
pub(super) fn show(app: &mut App, ctx: &egui::Context, now: f64) {
    let screen = ctx.content_rect();
    let w = shell::SIDEBAR_W;
    let busy = egui::Popup::is_any_open(ctx) || ctx.input(|i| i.pointer.any_down());
    if !busy && let Some(wait) = app.drawer.follow(ctx.input(|i| i.pointer.hover_pos()), screen.left(), screen.left() + w, now) {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait + 0.01));
    }
    app.drawer.at_mark = false;
    let t = theme::anim_bool(ctx, "drawer", app.drawer.up(), 0.2);
    if t <= 0.0 {
        app.drawer.shown = None;
        return;
    }
    app.sliding |= t < 1.0;
    // The picture gives way to nothing: it plays on beside it, a little darker once it's open.
    let dim = theme::anim_bool(ctx, "drawer-dim", app.drawer.open, 0.2);
    if dim > 0.0 {
        let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::unique("drawer-dim"));
        ctx.move_to_top(layer);
        let shut = egui::Area::new(layer.id).order(layer.order).fixed_pos(screen.min).constrain(false).interactable(app.drawer.open).show(ctx, |ui| {
            ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha((110.0 * dim) as u8));
            ui.allocate_rect(screen, Sense::click()).clicked()
        });
        if shut.inner {
            app.drawer.close();
        }
    }
    let r = Rect::from_min_size(pos2(screen.left() - w * (1.0 - t), screen.top()), vec2(w, screen.height()));
    app.drawer.shown = Some(r);
    let layer = egui::LayerId::new(egui::Order::Middle, egui::Id::unique("drawer"));
    ctx.move_to_top(layer);
    egui::Area::new(layer.id).order(layer.order).fixed_pos(r.min).constrain(false).show(ctx, |ui| {
        ui.set_clip_rect(screen);
        // Takes the pointer from the picture under it.
        ui.allocate_rect(r, Sense::click_and_drag());
        shell::hgradient(ui.painter(), Rect::from_min_size(r.right_top(), vec2(26.0, r.height())), Color32::from_black_alpha((90.0 * t) as u8), Color32::TRANSPARENT);
        ui.painter().rect_filled(r, 0.0, app.look().solid());
        ui.painter().vline(r.right() - 0.5, r.y_range(), egui::Stroke::new(1.0, theme::glass(0.1)));
        if !app.fullscreen {
            titlebar::drag_area(ui, r.with_max_y(r.top() + titlebar::HEIGHT), "drawer");
        }
        // Past the traffic lights, which stay over it.
        let top = if titlebar::lights_rect(ctx).is_some() { titlebar::HEIGHT } else { 16.0 };
        let inner = Rect::from_min_max(r.min + vec2(14.0, top), r.max - vec2(14.0, 16.0));
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt("drawer-in").max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
        shell::sidebar(app, &mut child, true);
    });
    if app.drawer.over(ctx.input(|i| i.pointer.hover_pos())) {
        pointer_hide::keep(ctx);
    }
    watch::wake(ctx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_comes_for_a_pointer_that_rests_at_the_edge_and_goes_once_its_left() {
        let mut d = Drawer::default();
        let at = |x: f32| Some(pos2(x, 300.0));
        // Only passing by.
        assert!(d.follow(at(2.0), 0.0, 236.0, 1.0).is_some());
        d.follow(at(80.0), 0.0, 236.0, 1.05);
        d.follow(at(2.0), 0.0, 236.0, 1.3);
        assert!(!d.up());
        d.follow(at(2.0), 0.0, 236.0, 1.31 + REST);
        assert!(d.up());
        d.follow(at(240.0), 0.0, 236.0, 2.0);
        assert!(d.up(), "a little past it");
        d.follow(at(400.0), 0.0, 236.0, 2.1);
        assert!(!d.up());
        // On the mark, as at the edge.
        d.at_mark = true;
        d.follow(at(110.0), 0.0, 236.0, 2.2);
        d.follow(at(110.0), 0.0, 236.0, 2.5);
        assert!(d.up());
        d.at_mark = false;
        d.follow(at(400.0), 0.0, 236.0, 2.6);
        // Opened by hand, the pointer going elsewhere leaves it.
        d.toggle();
        d.follow(at(700.0), 0.0, 236.0, 3.0);
        assert!(d.up());
        d.toggle();
        assert!(!d.up());
    }
}

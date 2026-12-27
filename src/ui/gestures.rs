//! What fingers on the trackpad do, taken before anything scrolls: two of them sideways over
//! the video look through it, and over the pages go back or on, as in Safari; a pinch over the
//! video goes to full screen and back. Up and down stays what it was, the volume or a scroll.
//! Also the video at twice its speed for as long as the button's held on it.

use egui::{Color32, Event, MouseWheelSource, MouseWheelUnit, Pos2, Rect, TouchPhase, Vec2, pos2, vec2};

use super::{App, widgets};
use crate::theme::{self, icon};

/// Still this long, a swipe is over, seconds.
const REST: f64 = 0.35;
/// A lift's momentum can start as fingers do, this soon after them.
const TAIL: f64 = 0.06;
/// How far a swipe over the pages goes before it counts, points.
const FAR: f32 = 110.0;
/// How long the button's held for the double speed, seconds, and how fast that is.
pub(super) const HOLD: f64 = 0.45;
pub(super) const HELD_SPEED: f32 = 2.0;

/// What's under the pointer.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Place {
    Picture,
    Pages,
    /// Nothing that's swiped sideways, or something that takes the wheel itself.
    Other,
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
enum Swipe {
    #[default]
    None,
    /// Not far enough yet to say which way.
    Undecided,
    /// Up or down: everyone else's.
    Passed,
    /// Sideways: how far, points.
    Scrub(f32),
    Turn(f32),
    /// Fingers lifted: what coasts after is dropped.
    Done,
}

/// What a frame's swipe came to.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Did {
    /// Looking through the video, this far from where it started; `true`: and that's it.
    Scrub(f32, bool),
    /// Back, or on.
    Turn(bool),
}

#[derive(Default)]
pub(super) struct Gestures {
    swipe: Swipe,
    moved: Vec2,
    last: f64,
    /// Where the video was as the swipe began.
    from: f32,
    pinch: f32,
    pinched: f64,
    /// Where the video's view has the picture, last frame.
    pub stage: Option<Rect>,
    /// The speed to go back to once the button's let go.
    pub held: Option<f32>,
}

impl Gestures {
    /// Takes the sideways swipes out of one frame's `events`, at `time`, over `place`.
    fn take(&mut self, events: &mut Vec<Event>, time: f64, place: Place) -> Option<Did> {
        let mut did = None;
        events.retain(|e| {
            let Event::MouseWheel { unit: MouseWheelUnit::Point, delta, phase, modifiers, source } = e else { return true };
            if modifiers.any() {
                return true;
            }
            let gap = time - std::mem::replace(&mut self.last, time);
            if *source == MouseWheelSource::Momentum {
                did = self.lift().or(did);
                return self.swipe != Swipe::Done;
            }
            // Momentum's first event can come as fingers'.
            let tail = self.swipe == Swipe::Done && gap < TAIL;
            if tail && *phase == TouchPhase::Start {
                return false;
            }
            if *phase == TouchPhase::Start || gap > REST || matches!(self.swipe, Swipe::None | Swipe::Done) {
                did = self.lift().or(did);
                self.swipe = if place == Place::Other { Swipe::Passed } else { Swipe::Undecided };
                self.moved = Vec2::ZERO;
            }
            self.moved += *delta;
            if self.swipe == Swipe::Undecided {
                let (x, y) = (self.moved.x.abs(), self.moved.y.abs());
                let (far, lean) = if place == Place::Picture { (6.0, 1.5) } else { (10.0, 2.0) };
                if x > far && x > y * lean {
                    self.swipe = if place == Place::Picture { Swipe::Scrub(0.0) } else { Swipe::Turn(0.0) };
                } else if y > 6.0 {
                    self.swipe = Swipe::Passed;
                }
            }
            let ours = match &mut self.swipe {
                Swipe::Scrub(x) => {
                    *x += delta.x;
                    did = Some(Did::Scrub(*x, false));
                    true
                }
                Swipe::Turn(x) => {
                    *x += delta.x;
                    true
                }
                _ => false,
            };
            if matches!(phase, TouchPhase::End | TouchPhase::Cancel) {
                did = self.lift().or(did);
            }
            !ours
        });
        did
    }

    /// The fingers are off: what the swipe comes to.
    fn lift(&mut self) -> Option<Did> {
        let did = match self.swipe {
            Swipe::Scrub(x) => Some(Did::Scrub(x, true)),
            Swipe::Turn(x) => (x.abs() >= FAR).then_some(Did::Turn(x > 0.0)),
            _ => return None,
        };
        self.swipe = Swipe::Done;
        did
    }

    fn swiping(&self) -> bool {
        matches!(self.swipe, Swipe::Scrub(_) | Swipe::Turn(_))
    }

    /// A pinch over the video so far, `by` more: whether it's apart (`true`) or together far
    /// enough to do something, once each time.
    fn pinched(&mut self, by: f32, time: f64) -> Option<bool> {
        if time - self.pinched > REST {
            self.pinch = 1.0;
        }
        self.pinched = time;
        if self.pinch <= 0.0 {
            // It has done what it does; the rest of it is nothing.
            return None;
        }
        self.pinch *= by;
        let apart = if self.pinch > 1.22 { true } else if self.pinch < 0.82 { false } else { return None };
        self.pinch = 0.0;
        Some(apart)
    }
}

/// How many seconds a point of swipe goes in a video `total` long: finely in a short one, and
/// no further than can be followed in a long one.
fn per_px(total: f32) -> f32 {
    (total / 2400.0).clamp(0.05, 1.2)
}

impl App {
    /// Before the frame, ahead of what the wheel does.
    pub(super) fn gesture_input(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput, bars: &[Rect]) {
        let time = raw.time.unwrap_or(0.0);
        let taken = self.mini.busy() || self.dialog.is_some() || self.palette.is_open() || egui::Popup::is_any_open(ctx) || ctx.input(|i| i.pointer.any_down());
        let at: Option<Pos2> = ctx.input(|i| i.pointer.latest_pos());
        let on_picture = self.watching && !self.drawer.over(at) && at.is_some_and(|p| self.gestures.stage.is_some_and(|r| r.contains(p)));
        let mut pinch = None;
        raw.events.retain(|e| {
            let Event::Zoom(by) = e else { return true };
            if on_picture && !taken {
                pinch = self.gestures.pinched(*by, time).or(pinch);
            }
            false
        });
        match pinch {
            Some(true) if !self.fullscreen => self.set_fullscreen(ctx, true),
            Some(true) => self.set_fill(true),
            Some(false) if self.fill => self.set_fill(false),
            Some(false) if self.fullscreen => self.set_fullscreen(ctx, false),
            Some(false) => self.watching = false,
            None => {}
        }
        let place = match at {
            _ if taken => Place::Other,
            Some(p) if bars.iter().any(|b| b.contains(p)) => Place::Other,
            Some(_) if on_picture => if self.length() > 0.0 && self.player.loaded() { Place::Picture } else { Place::Other },
            Some(_) => Place::Pages,
            None => Place::Other,
        };
        if !self.gestures.swiping() {
            self.gestures.from = self.player.position().as_secs_f32();
        }
        if let Some(did) = self.gestures.take(&mut raw.events, time, place) {
            self.wheel.stop();
            self.swiped(ctx, did);
        }
        // Up and down goes through the Shorts, but over their comments.
        if self.watching && self.shorts.on && !taken && !self.drawer.over(at) && !self.shorts.reads(at)
            && let Some(on) = self.shorts.wheel(&mut raw.events, time)
        {
            self.short_step(on);
            ctx.request_repaint();
        }
    }

    fn swiped(&mut self, ctx: &egui::Context, did: Did) {
        match did {
            Did::Scrub(x, over) => {
                let to = (self.gestures.from + x * per_px(self.length())).clamp(0.0, (self.length() - 0.5).max(0.0));
                self.seek_wheel_drop();
                if over {
                    self.seek_drag = None;
                    self.actions.push(super::Action::Seek(to));
                } else {
                    self.seek_drag = Some(to);
                }
            }
            Did::Turn(true) => self.nav_back(ctx),
            Did::Turn(false) => self.nav_forward(),
        }
        ctx.request_repaint();
    }

    /// Each frame: a swipe that just stopped is over, and the held speed goes with the button.
    pub(super) fn gesture_rest(&mut self, ctx: &egui::Context, now: f64) {
        if self.gestures.swiping() {
            let left = self.gestures.last + REST - now;
            if left > 0.0 {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(left + 0.01));
            } else if let Some(did) = self.gestures.lift() {
                self.swiped(ctx, did);
            }
        }
    }

    /// After the frame: the held speed goes with the button, and the arrow that says where a
    /// swipe over the pages goes.
    pub(super) fn gesture_after(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.pointer.primary_down())
            && let Some(speed) = self.gestures.held.take()
        {
            self.player.set_speed(speed);
        }
        let Swipe::Turn(x) = self.gestures.swipe else { return };
        let there = if x > 0.0 { self.fullscreen || self.watching || self.settings_open || !self.back.is_empty() } else { !self.forward.is_empty() };
        if !there {
            return;
        }
        let t = (x.abs() / FAR).min(1.0);
        let screen = ctx.content_rect();
        let in_from_edge = -22.0 + 56.0 * theme::ease_out(t);
        let c = pos2(if x > 0.0 { screen.left() + in_from_edge } else { screen.right() - in_from_edge }, screen.center().y);
        let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("swipe-arrow"));
        egui::Area::new(layer.id).order(layer.order).fixed_pos(c - vec2(22.0, 22.0)).constrain(false).interactable(false).show(ctx, |ui| {
            let full = t >= 1.0;
            ui.painter().circle_filled(c, 22.0, if full { Color32::from_gray(240) } else { Color32::from_black_alpha((170.0 * t) as u8) });
            let ink = if full { Color32::from_gray(20) } else { Color32::from_white_alpha((255.0 * t) as u8) };
            widgets::icon_at(ui, c, if x > 0.0 { icon::CHEVRON_LEFT } else { icon::CHEVRON_RIGHT }, 22.0, ink);
        });
    }

    /// The button on the picture: held a while, twice as fast until it's let go. Whether the
    /// press was that, and so no click.
    pub(super) fn hold_for_speed(&mut self, ui: &egui::Ui, resp: &egui::Response) -> bool {
        if let Some(since) = ui.input(|i| i.pointer.press_start_time().filter(|_| i.pointer.primary_down() && !i.pointer.is_decidedly_dragging()))
            && resp.is_pointer_button_down_on()
            && self.gestures.held.is_none()
            && self.playing()
        {
            let left = since + HOLD - ui.input(|i| i.time);
            if left <= 0.0 {
                self.gestures.held = Some(self.player.speed());
                self.player.set_speed(HELD_SPEED);
            } else {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(left + 0.01));
            }
        }
        self.gestures.held.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Modifiers;

    fn swipe(phase: TouchPhase, x: f32, y: f32) -> Event {
        Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(x, y), phase, modifiers: Modifiers::NONE, source: MouseWheelSource::Trackpad }
    }

    fn coast(x: f32) -> Event {
        Event::MouseWheel { unit: MouseWheelUnit::Point, delta: vec2(x, 0.0), phase: TouchPhase::Move, modifiers: Modifiers::NONE, source: MouseWheelSource::Momentum }
    }

    /// One event a frame, 16 ms apart: what each did, and how many were left for others.
    fn run(g: &mut Gestures, place: Place, from: f64, events: Vec<Event>) -> (Vec<Did>, usize) {
        let (mut did, mut left) = (Vec::new(), 0);
        for (i, e) in events.into_iter().enumerate() {
            let mut one = vec![e];
            did.extend(g.take(&mut one, from + 0.016 * i as f64, place));
            left += one.len();
        }
        (did, left)
    }

    #[test]
    fn sideways_over_the_video_looks_through_it_until_the_fingers_lift() {
        use TouchPhase::*;
        let mut g = Gestures::default();
        let (did, left) = run(&mut g, Place::Picture, 1.0, vec![swipe(Start, 8.0, 1.0), swipe(Move, 20.0, 2.0), swipe(End, 0.0, 0.0), swipe(Start, 30.0, 0.0), coast(40.0), coast(20.0)]);
        assert_eq!(did, [Did::Scrub(8.0, false), Did::Scrub(28.0, false), Did::Scrub(28.0, true)]);
        assert_eq!(left, 0, "nothing coasts on");
        // And the next is one of its own.
        let (did, _) = run(&mut g, Place::Picture, 2.0, vec![swipe(Start, -9.0, 0.0), swipe(End, 0.0, 0.0)]);
        assert_eq!(did.last(), Some(&Did::Scrub(-9.0, true)));
    }

    #[test]
    fn up_and_down_stays_a_scroll() {
        use TouchPhase::*;
        for place in [Place::Picture, Place::Pages, Place::Other] {
            let mut g = Gestures::default();
            let (did, left) = run(&mut g, place, 1.0, vec![swipe(Start, 1.0, 9.0), swipe(Move, 60.0, 20.0), swipe(End, 0.0, 0.0), coast(9.0)]);
            assert_eq!((did.len(), left), (0, 4), "{place:?}");
        }
    }

    #[test]
    fn a_page_turns_only_for_a_whole_swipe() {
        use TouchPhase::*;
        let turn = |x: f32| {
            let mut g = Gestures::default();
            run(&mut g, Place::Pages, 1.0, vec![swipe(Start, x / 2.0, 0.0), swipe(Move, x / 2.0, 3.0), swipe(End, 0.0, 0.0)]).0
        };
        assert_eq!(turn(160.0), [Did::Turn(true)]);
        assert_eq!(turn(-160.0), [Did::Turn(false)]);
        assert!(turn(60.0).is_empty());
    }

    #[test]
    fn a_pinch_does_one_thing() {
        let mut g = Gestures::default();
        let did: Vec<bool> = (0..20).filter_map(|i| g.pinched(1.05, 1.0 + 0.016 * f64::from(i))).collect();
        assert_eq!(did, [true]);
        let did: Vec<bool> = (0..20).filter_map(|i| g.pinched(0.95, 3.0 + 0.016 * f64::from(i))).collect();
        assert_eq!(did, [false]);
    }

    #[test]
    fn a_long_video_is_looked_through_faster() {
        assert_eq!((per_px(30.0), per_px(1200.0), per_px(36_000.0)), (0.05, 0.5, 1.2));
    }
}

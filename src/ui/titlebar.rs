//! The window's top. On macOS the system's frame stays (its corners, shadow, resizing and
//! full screen), but not its title strip: the app runs up to the window's top, and the
//! system's window buttons (the traffic lights) sit at the left of the app's own top row, on
//! its line. The empty top of the window moves it, and a double-click there maximizes it.

use egui::{Id, Pos2, Rect, Sense, Ui, ViewportCommand, vec2};

/// The top of the window, the search box's row included: its middle is the line the
/// search box and the logo share.
pub const HEIGHT: f32 = 56.0;

/// Where the traffic lights' left edge goes, and the room they take at the window's
/// top left (the lights, and as much again after them as before).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const LIGHTS_X: f32 = 20.0;
const LIGHTS_W: f32 = 84.0;
const LIGHTS_SPAN: f32 = 60.0;

#[cfg(target_os = "macos")]
const SIDEBAR_BUTTON_SIZE: f32 = 34.0;
#[cfg(target_os = "macos")]
const SIDEBAR_BUTTON_INSET: f32 = 14.0;

/// Center the traffic lights over the collapsed rail. The toggle shares the top row
/// with the content, so it doesn't need space down the full height of the sidebar.
pub fn rail_min() -> f32 {
    if inset() { LIGHTS_X + LIGHTS_SPAN + LIGHTS_X } else { 0.0 }
}

/// macOS: the system's window buttons over the app's top row, the system's title strip
/// gone. `FLICK_NATIVE_TITLEBAR` keeps the strip.
pub fn inset() -> bool {
    cfg!(target_os = "macos") && std::env::var_os("FLICK_NATIVE_TITLEBAR").is_none()
}

/// Full screen has no title bar: said once a frame, before drawing.
pub fn set_fullscreen(ctx: &egui::Context, on: bool) {
    ctx.data_mut(|d| d.insert_temp(Id::unique("titlebar-fullscreen"), on));
}

/// The app's top row is the title bar now: not in full screen.
fn shown(ctx: &egui::Context) -> bool {
    inset() && !ctx.data(|d| d.get_temp::<bool>(Id::unique("titlebar-fullscreen")).unwrap_or(false)) && !ctx.input(|i| i.viewport().fullscreen.unwrap_or(false))
}

/// The top margin above a row `row` tall at the top of the window: `normal`, or with the
/// app's title bar what centres it on the window buttons' line.
pub fn top_margin(normal: i8, row: f32) -> i8 {
    if inset() { ((HEIGHT - row) / 2.0).round() as i8 } else { normal }
}

/// macOS: the traffic lights' corner, at the window's top left, which what's drawn
/// there stays clear of. None in full screen, which has none.
pub fn lights_rect(ctx: &egui::Context) -> Option<Rect> {
    (inset() && shown(ctx)).then(|| Rect::from_min_size(ctx.content_rect().min, vec2(LIGHTS_W, HEIGHT)))
}

/// The space to leave at the left of a row along the top: `normal`, or past the traffic
/// lights when they're over its start.
pub fn left_gap(ctx: &egui::Context, row: Rect, normal: f32) -> f32 {
    match lights_rect(ctx) {
        Some(l) if row.left() < l.right() && row.top() < l.bottom() => (l.right() - row.left()).max(normal),
        _ => normal,
    }
}

#[cfg(target_os = "macos")]
pub fn sidebar_button_rect(ctx: &egui::Context, open_right: f32, back: Rect, collapse: f32) -> Rect {
    let size = egui::lerp(SIDEBAR_BUTTON_SIZE..=back.height(), collapse);
    // Stay at the expanded sidebar's trailing edge until Back needs that space.
    let right = (open_right - SIDEBAR_BUTTON_INSET).min(back.left() - 4.0);
    let y = egui::lerp(ctx.content_rect().top() + HEIGHT / 2.0..=back.center().y, collapse);
    Rect::from_center_size(Pos2::new(right - size / 2.0, y), egui::Vec2::splat(size))
}

/// Once a frame, before drawing: macOS keeps the traffic lights on the app's top row, and
/// Windows forgets where the maximize button was until it's drawn again (not in the mini
/// player or full screen). `full` means the full window layout is showing.
///
/// macOS puts them back where its own title strip would have them when it lays the
/// window out again (resized, full screen left, the frame back after the mini player),
/// and that can come after the frame drawn for the change. So for a moment after one,
/// it's looked at again a few times a second, until they stay put.
pub fn sync(ctx: &egui::Context, full: bool) {
    #[cfg(target_os = "macos")]
    if inset() {
        let id = Id::unique("titlebar-sync");
        let (now, state) = ctx.input(|i| (i.time, (i.viewport().inner_rect.map(|r| r.size()), i.viewport().fullscreen, i.focused)));
        let (last, until) = ctx.data(|d| d.get_temp::<((Option<egui::Vec2>, Option<bool>, bool), f64)>(id)).map_or((None, 0.0), |(l, u)| (Some(l), u));
        let until = if last != Some(state) { now + 1.0 } else { until };
        let moved = full && mac::sync(f64::from(HEIGHT) / 2.0, f64::from(LIGHTS_X));
        let until = if moved { until.max(now + 0.5) } else { until };
        ctx.data_mut(|d| d.insert_temp(id, (state, until)));
        if now < until {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
    let _ = (ctx, full);
}

/// Move the window by `rect` where nothing else on it takes the pointer; double-click
/// maximizes or restores it. Call it before what's drawn on that strip.
///
/// It only senses clicks: egui gives a drag to whatever senses drags under a button
/// that doesn't, so a press on Back that then moved would move the window. What moves
/// it is a press that landed here (nothing clickable on top), noted on the press
/// itself (egui forgets a press on something click-only once it moves too far for a
/// click), and then dragged. Not focusable: Tab skips it.
pub fn drag_area(ui: &Ui, rect: Rect, id: &str) {
    drag_area_with(ui, rect, id, false);
}

/// [`drag_area`] for a strip the search box is drawn over: a press that began in the box
/// stays the field's. Other strips over the window (Settings' scrim, the floating queue,
/// now playing) keep moving the window even where the still-laid-out box is under them.
pub fn drag_area_over_search(ui: &Ui, rect: Rect, id: &str) {
    drag_area_with(ui, rect, id, true);
}

fn drag_area_with(ui: &Ui, rect: Rect, id: &str, avoid_search: bool) {
    if !shown(ui.ctx()) {
        return;
    }
    if toggles(ui, &drag_strip_with(ui, rect, id, avoid_search)) {
        let max = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        // macOS: what System Settings › Desktop & Dock says a double-click on a title bar does.
        #[cfg(target_os = "macos")]
        match mac::double_click() {
            mac::DoubleClick::Minimize => return ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true)),
            mac::DoubleClick::Nothing => return,
            mac::DoubleClick::Zoom => {}
        }
        ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!max));
    }
}

/// Whether a click on the strip `resp` maximizes or restores the window: a finger's by
/// [`double_tapped`] alone. egui counts taps as clicks too, so letting its double-click in
/// as well would toggle the window back on a quick third tap.
fn toggles(ui: &Ui, resp: &egui::Response) -> bool {
    let finger = ui.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Touch { .. })));
    if finger { double_tapped(ui, resp) } else { resp.double_clicked() }
}

/// A finger's double tap on `resp`. A finger lands less exactly than a mouse clicks, and
/// egui's double-click wants both clicks within 6 points and 0.3 s (#190): a tap counts
/// within a touch target's width of the one before, and GNOME's double-click time.
fn double_tapped(ui: &Ui, resp: &egui::Response) -> bool {
    const DELAY: f64 = 0.4;
    const NEAR: f32 = 48.0;
    let (Some(at), true) = (resp.interact_pointer_pos(), resp.clicked()) else { return false };
    let now = ui.input(|i| i.time);
    let id = resp.id.with("tap");
    let double = ui.data(|d| d.get_temp::<(f64, Pos2)>(id)).is_some_and(|(t, p)| now - t < DELAY && p.distance(at) < NEAR);
    ui.data_mut(|d| {
        // A third tap starts over, rather than toggling back.
        if double {
            d.remove::<(f64, Pos2)>(id);
        } else {
            d.insert_temp(id, (now, at));
        }
    });
    double
}

/// [`drag_area`] without the double-click, with or without the system's frame (the mini
/// player moves by its background everywhere): the response, for the caller's double-click.
pub fn drag_strip(ui: &Ui, rect: Rect, id: &str) -> egui::Response {
    drag_strip_with(ui, rect, id, false)
}

fn drag_strip_with(ui: &Ui, rect: Rect, id: &str, avoid_search: bool) -> egui::Response {
    // Block widgets underneath (e.g. scrolled track row drag grips) from receiving drags
    // through the title bar, while keeping `titlebar-drag` click-only so buttons drawn on
    // top still win clicks without starting a window move.
    ui.interact(rect, Id::unique(("titlebar-drag-block", id)), Sense::DRAG);
    let resp = ui.interact(rect, Id::unique(("titlebar-drag", id)), Sense::CLICK);
    let pressed_here = resp.id.with("pressed");
    let (pressed, down, dragging, press) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.is_decidedly_dragging(), i.pointer.press_origin()));
    if pressed {
        let here = resp.is_pointer_button_down_on();
        ui.ctx().data_mut(|d| d.insert_temp(pressed_here, here));
    } else if !down {
        ui.ctx().data_mut(|d| d.remove::<bool>(pressed_here));
    }
    // A press that began in the search box is the field's, whatever the platform's hit test
    // says is on top of it: starting a move there would take the drag text selection needs.
    let in_box = avoid_search && press.is_some_and(|p| in_search_box(ui.ctx(), p));
    if !in_box && !resp.double_clicked() && down && dragging && ui.ctx().data_mut(|d| d.remove_temp::<bool>(pressed_here)).unwrap_or(false) {
        // egui-winit skips StartDrag for an unfocused window. The mini player
        // deliberately leaves the other app in front, even on a click.
        #[cfg(target_os = "macos")]
        if !ui.input(|i| i.focused) {
            mac::drag_unfocused();
            return resp;
        }
        // Once: the system moves the window until the button is let go.
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    resp
}

/// Where the search box was drawn, and on which pass: the top bar keeps it here.
///
/// The bar draws its drag areas before the box, so judging a press there can only go by
/// where the box was last pass. The pass guards against a box nothing draws anymore.
const SEARCH_BOX: &str = "search-box-rect";
/// How many passes back that may be, so a pass that skips drawing the box doesn't hand its
/// drags back to the window.
const SEARCH_BOX_STALE: u64 = 2;

/// Note where the search box was drawn this pass: a drag that starts in it is the field's,
/// never the window's.
pub fn set_search_box(ctx: &egui::Context, rect: Rect) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(Id::unique(SEARCH_BOX), (rect, pass)));
}

/// Whether a press at `pos` began in the search box, as last pass drew it.
fn in_search_box(ctx: &egui::Context, pos: Pos2) -> bool {
    let seen = ctx.data(|d| d.get_temp::<(Rect, u64)>(Id::unique(SEARCH_BOX)));
    press_in_search_box(pos, seen, ctx.cumulative_pass_nr())
}

/// [`in_search_box`]'s decision apart from egui: the box only counts while it's fresh, so
/// one left by a pass that no longer draws it doesn't hold the window still.
fn press_in_search_box(pos: Pos2, seen: Option<(Rect, u64)>, now: u64) -> bool {
    seen.is_some_and(|(rect, pass)| now <= pass.saturating_add(SEARCH_BOX_STALE) && rect.contains(pos))
}

/// macOS: the main window's view, from `main`.
#[cfg(target_os = "macos")]
pub fn set_view(ns_view: *mut std::ffi::c_void) {
    mac::init(ns_view);
}

#[cfg(target_os = "macos")]
pub use mac::set_mini;

#[cfg(target_os = "macos")]
mod mac {
    use std::sync::atomic::{AtomicPtr, Ordering};

    use objc2::rc::Retained;
    use objc2::{MainThreadMarker, Message};
    use objc2::runtime::{AnyClass, NSObjectProtocol};
    use objc2_app_kit::{NSTitlebarSeparatorStyle, NSView, NSWindow, NSWindowButton, NSWindowStyleMask, NSWindowTitleVisibility};
    use objc2_foundation::{NSClassFromString, NSPoint, NSProcessInfo, NSString, NSUserDefaults};

    static VIEW: AtomicPtr<std::ffi::c_void> = AtomicPtr::new(std::ptr::null_mut());
    static WARN_ONCE: std::sync::Once = std::sync::Once::new();

    pub fn init(ns_view: *mut std::ffi::c_void) {
        VIEW.store(ns_view, Ordering::Relaxed);
    }

    fn main_window() -> Option<Retained<NSWindow>> {
        let ptr = VIEW.load(Ordering::Relaxed);
        if ptr.is_null() || MainThreadMarker::new().is_none() {
            return None;
        }
        // SAFETY: winit's view of the main window, alive as long as the app's loop that
        // calls this, and used on the main thread.
        let view = unsafe { &*(ptr as *const NSView) };
        view.window()
    }

    pub fn drag_unfocused() {
        let Some(window) = main_window() else { return };
        if let Some(event) = window.currentEvent()
            && event.r#type() == objc2_app_kit::NSEventType::LeftMouseDragged
        {
            window.performWindowDragWithEvent(&event);
        }
    }

    /// Keep AppKit's rounded frame while the mini player fills the title bar.
    pub fn set_mini(mini: bool) {
        let Some(window) = main_window() else { return };
        let inset = mini || super::inset();
        let mut mask = window.styleMask();
        mask.set(NSWindowStyleMask::FullSizeContentView, inset);
        if mask != window.styleMask() {
            set_mask(&window, mask);
        }
        // With another app in front, AppKit takes presses in the transparent
        // title bar for dragging before the mini player's buttons see them.
        // Let drag_strip start the move only on the background.
        window.setMovable(!mini);
        window.setTitlebarAppearsTransparent(inset);
        window.setTitleVisibility(if inset { NSWindowTitleVisibility::Hidden } else { NSWindowTitleVisibility::Visible });
        if macos_major() < 26 {
            window.setTitlebarSeparatorStyle(if inset { NSTitlebarSeparatorStyle::None } else { NSTitlebarSeparatorStyle::Automatic });
        }
        for kind in [NSWindowButton::CloseButton, NSWindowButton::MiniaturizeButton, NSWindowButton::ZoomButton] {
            if let Some(button) = window.standardWindowButton(kind) {
                button.setHidden(mini);
            }
        }
    }

    /// Put the traffic lights' left edge at `left` and their middle `center_y` down from
    /// the window's top. Whether the buttons moved.
    pub fn sync(center_y: f64, left: f64) -> bool {
        let Some(window) = main_window() else { return false };
        let mask = window.styleMask();
        // Borderless is the compact pill; full screen has macOS's own top, sliding down.
        if !mask.contains(NSWindowStyleMask::Titled) || mask.contains(NSWindowStyleMask::FullScreen) {
            return false;
        }
        if !mask.contains(NSWindowStyleMask::FullSizeContentView) {
            // Restoring decorations after the compact pill resets the style mask.
            set_mask(&window, mask | NSWindowStyleMask::FullSizeContentView);
        }
        if !window.titlebarAppearsTransparent() {
            window.setTitlebarAppearsTransparent(true);
            window.setTitleVisibility(NSWindowTitleVisibility::Hidden);
        }
        // Older macOS draws a line under the strip of its own (#655).
        if macos_major() < 26 && window.titlebarSeparatorStyle() != NSTitlebarSeparatorStyle::None {
            window.setTitlebarSeparatorStyle(NSTitlebarSeparatorStyle::None);
        }
        let Some(close) = window.standardWindowButton(NSWindowButton::CloseButton) else { return false };
        // The lights' widget, the buttons' bar, what holds the bar, and what holds that.
        // SAFETY: AppKit's own views, kept alive by the window for as long as this runs.
        let Some(bar) = (unsafe { close.superview() }) else { return false };
        let Some(holder) = (unsafe { bar.superview() }) else { return false };
        let Some(frame_view) = (unsafe { holder.superview() }) else { return false };
        // In the window's own coordinates: from its bottom left, up.
        let at = close.convertRect_toView(close.bounds(), None);
        let height = window.frame().size.height;
        let dx = left - at.origin.x;
        let down = center_y - (height - (at.origin.y + at.size.height / 2.0));
        if dx.abs() < 0.5 && down.abs() < 0.5 {
            return false;
        }
        if macos_major() >= 26 {
            // Tahoe's lights are SwiftUI-hosted views that draw their own highlight, so
            // each widget moves on its own, within the bar (see `move_lights`): what the
            // older move displaced here was the whole chrome, the strip included, which
            // ended up inside the window — the window's top edge showing above it as a
            // dark gap, and the strip's own top edge reading as the bright hairline
            // through the app's top row (#383).
            return move_lights(&holder, dx, down);
        }
        // Older macOS keeps the buttons in their bar. The container holding the bar stays
        // pinned to the window's top edge and is made as tall as the lights need to sit at
        // `center_y`, and the buttons move within it. Moving the container down into the
        // window instead showed its top edge as a bright hairline with a gap above it
        // (#655, the same as #383 on Tahoe). Where the pointer highlights the buttons may
        // still follow their default spot (winit#4466).
        let mut buttons = vec![close.clone()];
        buttons.extend([NSWindowButton::MiniaturizeButton, NSWindowButton::ZoomButton].into_iter().filter_map(|b| window.standardWindowButton(b)));
        let flipped = frame_view.isFlipped();
        let bar_height = (center_y * 2.0).max(close.frame().size.height);
        let mut rect = holder.frame();
        rect.size.height = bar_height;
        rect.origin.y = if flipped { 0.0 } else { height - bar_height };
        holder.setFrame(rect);
        let mut inner = bar.frame();
        inner.origin.y = 0.0;
        inner.size.height = bar_height;
        bar.setFrame(inner);
        for button in &buttons {
            let f = button.frame();
            // Down counts from the top; the frame's y runs whichever way the bar's own
            // coordinates do.
            let top = center_y - f.size.height / 2.0;
            let y = if bar.isFlipped() { top } else { bar_height - f.size.height - top };
            button.setFrameOrigin(NSPoint::new(f.origin.x + dx, y));
        }
        true
    }

    /// The macOS major version, e.g. 26 on Tahoe.
    fn macos_major() -> isize {
        NSProcessInfo::processInfo().operatingSystemVersion().majorVersion
    }

    /// Move the traffic lights themselves: the close, minimize and zoom widget views,
    /// each by (`dx`, `down`) — `down` towards the window's bottom — inside the bar
    /// that holds them. The bar and the container above it stay at the window's top
    /// edge, where macOS laid them out: moving the whole chrome displaced the strip
    /// into the window, leaving the window's top edge showing, and the strip's own
    /// top read as the bright hairline there (#383). All three move or none do: with
    /// one missing they'd never line up, so the others would move again on every sync.
    /// Whether they moved.
    fn move_lights(holder: &NSView, dx: f64, down: f64) -> bool {
        let names = ["_NSThemeCloseWidget", "_NSThemeWidget", "_NSThemeZoomWidget"];
        let classes: Vec<&AnyClass> = names.iter().filter_map(|name| NSClassFromString(&NSString::from_str(name))).collect();
        let mut widgets = Vec::new();
        let lights = match classes[..] {
            [close, mini, zoom] => {
                find_lights(holder, &classes, &mut widgets);
                let pick = |f: &dyn Fn(&NSView) -> bool| widgets.iter().find(|w| f(w));
                // Minimize's class may be the other two's superclass: it's the one that's neither.
                [
                    pick(&|w| w.isKindOfClass(close)),
                    pick(&|w| w.isKindOfClass(mini) && !w.isKindOfClass(close) && !w.isKindOfClass(zoom)),
                    pick(&|w| w.isKindOfClass(zoom)),
                ]
            }
            _ => [None; 3],
        };
        let [Some(close), Some(mini), Some(zoom)] = lights else {
            // Once: a macOS that renamed these classes must not spam the log on every sync while mispositioned.
            WARN_ONCE.call_once(|| log::warn!("title bar: the traffic lights weren't all found, so they stay where macOS put them"));
            return false;
        };
        for light in [close, mini, zoom] {
            move_light(light, dx, down);
        }
        true
    }

    /// The traffic lights' widgets at or below `view`, the outermost match only: a view
    /// inside a widget that matches too (one of its own hosted views) would move twice.
    fn find_lights(view: &NSView, classes: &[&AnyClass], out: &mut Vec<Retained<NSView>>) {
        if classes.iter().any(|class| view.isKindOfClass(class)) {
            out.push(view.retain());
            return;
        }
        for sub in view.subviews().iter() {
            find_lights(&sub, classes, out);
        }
    }

    fn move_light(view: &NSView, dx: f64, down: f64) {
        // SAFETY: AppKit's own views, kept alive by the window for as long as this runs.
        let Some(bar) = (unsafe { view.superview() }) else { return };
        let f = view.frame();
        // Down counts from the top, but the frame's y runs whichever way the bar's own
        // coordinates do.
        let h = bar.frame().size.height;
        let top = if bar.isFlipped() { f.origin.y } else { h - f.origin.y - f.size.height } + down;
        let y = if bar.isFlipped() { top } else { h - f.size.height - top };
        view.setFrameOrigin(NSPoint::new(f.origin.x + dx, y));
    }

    /// Keep the content height and window top when restoring the inset title bar.
    /// AppKit can shrink the frame around the content while keeping its bottom fixed.
    fn set_mask(window: &NSWindow, mask: NSWindowStyleMask) {
        let content = || window.contentView().map(|v| v.frame().size.height);
        let before = content();
        let top = window.frame().max().y;
        window.setStyleMask(mask);
        if let (Some(before), Some(after)) = (before, content()) {
            let frame = window.frame();
            let mut target = frame;
            target.size.height += before - after;
            target.origin.y = top - target.size.height;
            if target != frame {
                window.setFrame_display(target, true);
            }
        }
    }

    pub enum DoubleClick {
        Zoom,
        Minimize,
        Nothing,
    }

    /// What System Settings › Desktop & Dock › "Double-click a window's title bar to" says.
    pub fn double_click() -> DoubleClick {
        let defaults = NSUserDefaults::standardUserDefaults();
        match defaults.stringForKey(&NSString::from_str("AppleActionOnDoubleClick")).map(|s| s.to_string()).as_deref() {
            Some("Minimize") => DoubleClick::Minimize,
            Some("None") => DoubleClick::Nothing,
            Some(_) => DoubleClick::Zoom,
            // Older systems: a switch for minimizing, zooming otherwise.
            None if defaults.boolForKey(&NSString::from_str("AppleMiniaturizeOnDoubleClick")) => DoubleClick::Minimize,
            None => DoubleClick::Zoom,
        }
    }
}

#[cfg(test)]
mod tap_tests {
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, pos2, vec2};

    /// Two clicks on a title bar strip, `gap` seconds and `dx` points apart, by a finger
    /// (as egui-winit sends a tap: the touch with the pointer's events) or the mouse:
    /// whether the second one maximizes, as `drag_area` decides.
    fn second_is_double(finger: bool, gap: f64, dx: f32) -> bool {
        let doubles = toggles(finger, &[(0.5, 0.0), (0.5 + gap, dx)]);
        assert!(doubles <= 1);
        doubles == 1
    }

    /// Clicks on a title bar strip at (seconds, points right): how many times the window
    /// would maximize or restore.
    fn toggles(finger: bool, clicks: &[(f64, f32)]) -> usize {
        let ctx = egui::Context::default();
        crate::theme::install_fonts(&ctx, "");
        let click = |t: f64, p: Pos2, id: u64| {
            let touch = |phase| Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(id), phase, pos: p, force: None };
            let button = |pressed| Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            match finger {
                true => vec![(t, vec![touch(egui::TouchPhase::Start), Event::PointerMoved(p), button(true)]), (t + 0.08, vec![touch(egui::TouchPhase::End), button(false), Event::PointerGone])],
                false => vec![(t, vec![Event::PointerMoved(p), button(true)]), (t + 0.08, vec![button(false)])],
            }
        };
        let mut frames = vec![(0.0, vec![])];
        for (n, &(t, dx)) in clicks.iter().enumerate() {
            frames.extend(click(t, pos2(300.0 + dx, 20.0), n as u64 + 1));
        }
        let mut doubles = 0;
        for (t, events) in frames {
            let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))), time: Some(t), events, ..Default::default() };
            let mut out = ctx.run_ui(raw, |ui| {
                let strip = super::drag_strip(ui, Rect::from_min_size(Pos2::ZERO, vec2(800.0, 50.0)), "test");
                doubles += usize::from(super::toggles(ui, &strip));
            });
            out.textures_delta.clear();
        }
        doubles
    }

    /// A quick triple tap maximizes once, whichever pair of taps egui would take as a
    /// double-click.
    #[test]
    fn a_quick_triple_tap_maximizes_once() {
        assert_eq!(toggles(true, &[(0.5, 0.0), (0.65, 0.0), (0.8, 0.0)]), 1);
        assert_eq!(toggles(true, &[(0.5, 0.0), (0.85, 0.0), (1.0, 0.0)]), 1);
    }

    #[test]
    fn a_finger_double_taps_the_title_bar_as_a_finger_lands() {
        // What egui's double-click already takes.
        assert!(second_is_double(true, 0.15, 0.0));
        // A finger's second tap a little beside the first, or a little later.
        assert!(second_is_double(true, 0.15, 8.0));
        assert!(second_is_double(true, 0.35, 0.0));
        // Too late, or somewhere else: two taps.
        assert!(!second_is_double(true, 0.5, 0.0));
        assert!(!second_is_double(true, 0.15, 60.0));
    }

    #[test]
    fn the_mouse_double_clicks_as_before() {
        assert!(second_is_double(false, 0.15, 0.0));
        assert!(!second_is_double(false, 0.15, 8.0));
        assert!(!second_is_double(false, 0.35, 0.0));
    }

    /// A press that began in the search box never moves the window, while the box is the
    /// one last drawn: its drags are the field's (selecting text).
    #[test]
    fn a_press_in_the_search_box_is_not_the_title_bars() {
        let box_rect = Rect::from_min_size(pos2(100.0, 10.0), vec2(200.0, 40.0));
        let inside = pos2(200.0, 30.0);
        assert!(super::press_in_search_box(inside, Some((box_rect, 7)), 7));
        // The top bar draws its drag areas before the box, and can skip a pass.
        assert!(super::press_in_search_box(inside, Some((box_rect, 7)), 9));
        assert!(!super::press_in_search_box(inside, Some((box_rect, 7)), 10));
        // Outside it, and before the box was ever drawn, the bar still moves the window.
        assert!(!super::press_in_search_box(pos2(50.0, 30.0), Some((box_rect, 7)), 7));
        assert!(!super::press_in_search_box(inside, None, 7));
    }

    #[test]
    fn dragging_title_bar_does_not_drag_widgets_underneath() {
        let strip_rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 50.0));
        let btn_rect = Rect::from_min_size(pos2(200.0, 5.0), vec2(80.0, 40.0));
        let run_drag = |start: Pos2, end: Pos2, with_top_button: bool| -> (bool, bool) {
            let ctx = egui::Context::default();
            crate::theme::install_fonts(&ctx, "");
            let frames = [
                (0.0, vec![]),
                (0.1, vec![Event::PointerMoved(start), Event::PointerButton { pos: start, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]),
                (0.2, vec![Event::PointerMoved(end)]),
                (0.3, vec![Event::PointerButton { pos: end, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]),
            ];
            let mut started_drag = false;
            let mut under_dragged = false;
            for (t, events) in frames {
                let raw = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))), time: Some(t), events, ..Default::default() };
                let mut out = ctx.run_ui(raw, |ui| {
                    let under = ui.interact(strip_rect, egui::Id::unique("under-grip"), egui::Sense::DRAG);
                    under_dragged |= under.dragged();
                    super::drag_strip(ui, strip_rect, "test");
                    if with_top_button {
                        ui.interact(btn_rect, egui::Id::unique("top-btn"), egui::Sense::CLICK);
                    }
                });
                out.textures_delta.clear();
                if let Some(vp) = out.viewport_output.get(&egui::ViewportId::ROOT) {
                    started_drag |= vp.commands.iter().any(|c| matches!(c, egui::ViewportCommand::StartDrag));
                }
            }
            (started_drag, under_dragged)
        };

        // Dragging empty title bar starts window drag without dragging the row underneath.
        let (started_drag, under_dragged) = run_drag(pos2(100.0, 20.0), pos2(125.0, 20.0), false);
        assert!(started_drag);
        assert!(!under_dragged);

        // Dragging off a button on top neither starts window drag nor drags the row underneath.
        let (started_drag, under_dragged) = run_drag(pos2(220.0, 20.0), pos2(245.0, 20.0), true);
        assert!(!started_drag);
        assert!(!under_dragged);
    }
}

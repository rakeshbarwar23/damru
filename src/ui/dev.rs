//! Dev hooks: test screenshots, the theme tour, frame pacing and `FLICK_*` variables.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;


/// Dev hook: `FLICK_SCREENSHOT=out.png` saves the app's own framebuffer after
/// `FLICK_SCREENSHOT_AT` seconds (default 8), independent of OS window capture.
/// `FLICK_SCREENSHOT_BURST=<n>` instead keeps the next n frames from `FLICK_SCREENSHOT_AT`
/// (in memory, so saving doesn't slow them) and then writes `<stem>_<i>_<ms>.png`,
/// `ms` being each frame's time: a filmstrip of an animation and its frame pacing.
pub(super) fn dev_screenshot(ctx: &egui::Context, now: f64) {
    let Some(path) = dev_var("FLICK_SCREENSHOT") else { return };
    let at: f64 = dev_var("FLICK_SCREENSHOT_AT").and_then(|v| v.parse().ok()).unwrap_or(8.0);
    if let Some(n) = dev_var("FLICK_SCREENSHOT_BURST").and_then(|v| v.parse::<usize>().ok()) {
        static FRAMES: std::sync::Mutex<Vec<(f64, Arc<egui::ColorImage>)>> = std::sync::Mutex::new(Vec::new());
        static REQUESTED: AtomicUsize = AtomicUsize::new(0);
        static DONE: AtomicBool = AtomicBool::new(false);
        if DONE.load(Ordering::Relaxed) {
            return;
        }
        if now >= at && REQUESTED.load(Ordering::Relaxed) < n {
            REQUESTED.fetch_add(1, Ordering::Relaxed);
            let c = ctx.clone();
            ctx.request_screenshot(move |img| {
                FRAMES.lock().unwrap().push((now, img));
                c.request_repaint();
            });
            ctx.request_repaint();
        } else if now < at {
            ctx.request_repaint_after(Duration::from_secs_f64(at - now));
        } else if FRAMES.lock().unwrap().len() == n {
            let path = std::path::PathBuf::from(path);
            let shots = std::mem::take(&mut *FRAMES.lock().unwrap());
            DONE.store(true, Ordering::Relaxed);
            std::thread::spawn(move || {
                let t0 = shots[0].0;
                for (i, (t, img)) in shots.iter().enumerate() {
                    let [w, h] = img.size;
                    let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                    let out = path.with_file_name(format!("{}_{i:03}_{:04}.png", path.file_stem().unwrap_or_default().to_string_lossy(), ((t - t0) * 1000.0) as u32));
                    if let Some(img) = image::RgbaImage::from_raw(w as u32, h as u32, bytes) {
                        let _ = img.save(out);
                    }
                }
                log::info!("screenshot saved ({} frames)", shots.len());
            });
        }
        return;
    }
    let requested = egui::Id::unique("dev-shot-requested");
    if now >= at && !ctx.data(|d| d.get_temp::<bool>(requested).unwrap_or(false)) {
        ctx.data_mut(|d| d.insert_temp(requested, true));
        ctx.request_screenshot(move |img| {
            let [w, h] = img.size;
            let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
            match image::RgbaImage::from_raw(w as u32, h as u32, bytes).map(|i| i.save(&path)) {
                Some(Ok(())) => log::info!("screenshot saved"),
                other => log::warn!("screenshot failed: {other:?}"),
            }
        });
    } else if now < at {
        ctx.request_repaint_after(Duration::from_secs_f64(at - now));
    }
}

/// Dev hook: `FLICK_SCRIPT="<secs>:<step>;…"` drives a test window that has no mouse or
/// keyboard, with seconds from the first frame. Steps: `m:x,y` moves the pointer, `c:x,y`
/// clicks, `d:x,y` and `u:x,y` press and let go there (a drag, with moves between), `md:x,y` and `mu:x,y` the same with the middle button, `r:w,h` resizes, `t:text` types, `k:esc` presses Esc (`k:f` F, `k:enter` Enter, `k:ArrowLeft` ←, and so on), `a:1` holds Alt down until `a:0`, `w:n` scrolls n lines (down), `f:n` flicks a touchpad n pixels (down) over 0.1 s, as Wayland sends it, `g:n` two fingers n pixels sideways (right) over 0.5 s, `s:name` saves `<FLICK_SCRIPT_DIR>/name.png`, `q` quits.
pub(super) fn dev_script(ctx: &egui::Context, raw: &mut egui::RawInput) {
    use std::sync::OnceLock;
    use std::time::Instant;
    enum Step {
        Move(egui::Pos2),
        Press(egui::Pos2, egui::PointerButton, bool),
        Resize(egui::Pos2),
        Text(&'static str),
        Key(egui::Key),
        Alt(bool),
        Wheel(f32),
        Swipe(egui::TouchPhase, egui::Vec2),
        Shot(&'static str),
        Quit,
    }
    let Some(script) = dev_var("FLICK_SCRIPT") else { return };
    static START: OnceLock<Instant> = OnceLock::new();
    static STEPS: OnceLock<Vec<(f64, Step)>> = OnceLock::new();
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    static ALT: AtomicBool = AtomicBool::new(false);
    let steps = STEPS.get_or_init(|| {
        let point = |v: &str| v.split_once(',').and_then(|(x, y)| Some(egui::pos2(x.parse().ok()?, y.parse().ok()?)));
        let button = |kind: &str| if kind.starts_with('m') { egui::PointerButton::Middle } else { egui::PointerButton::Primary };
        let mut steps = Vec::new();
        for step in script.split(';') {
            let mut parts = step.splitn(3, ':');
            let (Some(at), Some(kind)) = (parts.next().and_then(|t| t.trim().parse::<f64>().ok()), parts.next()) else { continue };
            let value = parts.next().unwrap_or("");
            match (kind, point(value)) {
                ("m", Some(p)) => steps.push((at, Step::Move(p))),
                ("c", Some(p)) => steps.extend([(at, Step::Move(p)), (at + 0.2, Step::Press(p, egui::PointerButton::Primary, true)), (at + 0.3, Step::Press(p, egui::PointerButton::Primary, false))]),
                // Press and let go as two steps, with moves between them: a drag.
                ("d" | "md", Some(p)) => steps.extend([(at, Step::Move(p)), (at, Step::Press(p, button(kind), true))]),
                ("u" | "mu", Some(p)) => steps.extend([(at, Step::Move(p)), (at, Step::Press(p, button(kind), false))]),
                ("r", Some(p)) => steps.push((at, Step::Resize(p))),
                ("t", _) => steps.push((at, Step::Text(value))),
                ("k", _) if let Some(key) = script_key(value) => steps.push((at, Step::Key(key))),
                ("a", _) => steps.push((at, Step::Alt(value == "1"))),
                ("w", _) if value.parse::<f32>().is_ok() => steps.push((at, Step::Wheel(value.parse().unwrap_or(0.0)))),
                ("f", _) if value.parse::<f32>().is_ok() => {
                    // 6 moves 20 ms apart, then the fingers lift (Wayland's axis stop).
                    let n: f32 = value.parse().unwrap_or(0.0);
                    steps.push((at, Step::Swipe(egui::TouchPhase::Start, egui::vec2(0.0, -n / 6.0))));
                    steps.extend((1..6).map(|i| (at + 0.02 * f64::from(i), Step::Swipe(egui::TouchPhase::Move, egui::vec2(0.0, -n / 6.0)))));
                    steps.push((at + 0.11, Step::Swipe(egui::TouchPhase::End, egui::Vec2::ZERO)));
                }
                ("g", _) if value.parse::<f32>().is_ok() => {
                    let by = egui::vec2(value.parse().unwrap_or(0.0) / 10.0, 0.0);
                    steps.push((at, Step::Swipe(egui::TouchPhase::Start, by)));
                    steps.extend((1..10).map(|i| (at + 0.05 * f64::from(i), Step::Swipe(egui::TouchPhase::Move, by))));
                    steps.push((at + 0.7, Step::Swipe(egui::TouchPhase::End, egui::Vec2::ZERO)));
                }
                ("s", _) => steps.push((at, Step::Shot(value))),
                ("q", _) => steps.push((at, Step::Quit)),
                _ => log::warn!("FLICK_SCRIPT: can't read {step}"),
            }
        }
        steps.sort_by(|a, b| a.0.total_cmp(&b.0));
        steps
    });
    let now = START.get_or_init(Instant::now).elapsed().as_secs_f64();
    let mut next = NEXT.load(Ordering::Relaxed);
    while let Some((_, step)) = steps.get(next).filter(|(at, _)| *at <= now) {
        next += 1;
        match step {
            Step::Move(p) => raw.events.push(egui::Event::PointerMoved(*p)),
            Step::Press(p, button, pressed) => raw.events.push(egui::Event::PointerButton { pos: *p, button: *button, pressed: *pressed, modifiers: egui::Modifiers::NONE }),
            Step::Resize(p) => ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(p.to_vec2())),
            Step::Text(text) => raw.events.push(egui::Event::Text((*text).to_owned())),
            // Positive scrolls down, in lines.
            Step::Wheel(n) => raw.events.push(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, -*n), phase: egui::TouchPhase::Move, modifiers: egui::Modifiers::NONE, source: egui::MouseWheelSource::Wheel }),
            Step::Swipe(phase, by) => raw.events.push(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: *by, phase: *phase, modifiers: egui::Modifiers::NONE, source: egui::MouseWheelSource::Unknown }),
            Step::Key(key) => {
                for pressed in [true, false] {
                    raw.events.push(egui::Event::Key { key: *key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE });
                }
            }
            Step::Alt(down) => {
                ALT.store(*down, Ordering::Relaxed);
                raw.events.push(egui::Event::ModifiersChanged(if *down { egui::Modifiers::ALT } else { egui::Modifiers::NONE }));
                // As a real Alt comes: a key held down too.
                raw.events.push(egui::Event::Key { key: egui::Key::AltLeft, physical_key: None, pressed: *down, repeat: false, modifiers: if *down { egui::Modifiers::ALT } else { egui::Modifiers::NONE } });
            }
            Step::Shot(name) => {
                let path = std::path::Path::new(dev_var("FLICK_SCRIPT_DIR").unwrap_or(".")).join(shot_file(name));
                ctx.request_screenshot(move |img| {
                    let [w, h] = img.size;
                    let bytes: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                    if let Some(Err(e)) = image::RgbaImage::from_raw(w as u32, h as u32, bytes).map(|i| i.save(&path)) {
                        log::warn!("screenshot failed: {e}");
                    }
                });
            }
            Step::Quit => std::process::exit(0),
        }
    }
    NEXT.store(next, Ordering::Relaxed);
    // Held, as a real Alt is: in the focused window.
    if ALT.load(Ordering::Relaxed) {
        raw.focused = true;
    }
    // A repaint asked for here wouldn't last the frame: an idle window has to be kept going.
    static TICKING: AtomicBool = AtomicBool::new(false);
    if !TICKING.swap(true, Ordering::Relaxed) {
        let ctx = ctx.clone();
        // Until the script ends: a test of what happens after it shouldn't see these frames.
        std::thread::spawn(move || {
            while NEXT.load(Ordering::Relaxed) < STEPS.get().map_or(usize::MAX, Vec::len) {
                ctx.request_repaint();
                std::thread::sleep(Duration::from_millis(30));
            }
            ctx.request_repaint();
        });
    }
}

/// `FLICK_SCRIPT`'s `s:<name>`, as a file: `.png` added unless it's there already (#362).
fn shot_file(name: &str) -> String {
    if name.ends_with(".png") { name.to_owned() } else { format!("{name}.png") }
}

/// `FLICK_SCRIPT`'s `k:<key>`: a key by egui's name for it, the first letter in either case.
/// Uppercasing the whole name found letters but no longer "Enter", "Tab" or the arrows.
fn script_key(name: &str) -> Option<egui::Key> {
    let mut chars = name.chars();
    let first = chars.next()?;
    egui::Key::from_name(name).or_else(|| egui::Key::from_name(&format!("{}{}", first.to_uppercase(), chars.as_str())))
}

/// A `FLICK_*` dev hook, read once: several are checked every frame.
pub(super) fn dev_var(name: &str) -> Option<&'static str> {
    static VARS: std::sync::OnceLock<std::collections::HashMap<String, String>> = std::sync::OnceLock::new();
    VARS.get_or_init(|| {
        std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?))).filter(|(k, _)| k.starts_with("FLICK_")).collect()
    })
    .get(name)
    .map(String::as_str)
}

/// Dev hook: `FLICK_PROBE=1` logs, each time the pointer stops somewhere new (`FLICK_SCRIPT`'s
/// `m:x,y`), whether a press there would go to the title bar (move the window, maximize on
/// a double-click), and how many widgets are under it.
pub(super) fn dev_probe(ctx: &egui::Context) {
    use std::sync::Mutex;
    if dev_var("FLICK_PROBE").is_none() {
        return;
    }
    static LAST: Mutex<Option<egui::Pos2>> = Mutex::new(None);
    let Some(p) = ctx.input(|i| i.pointer.hover_pos()) else { return };
    {
        let mut last = LAST.lock().unwrap();
        if *last == Some(p) {
            return;
        }
        *last = Some(p);
    }
    let (hovered, under) = ctx.viewport(|v| (v.interact_widgets.hovered.clone(), v.interact_widgets.contains_pointer.len()));
    let names = ["main", "main-over", "band-back", "capsule-back", "now-playing", "queue-float"];
    let title = names.iter().any(|n| hovered.contains(&egui::Id::unique(("titlebar-drag", *n)))) || hovered.contains(&egui::Id::unique("np-full-top"));
    log::info!("probe {:.0},{:.0}: title bar {}, {} hovered, {under} under", p.x, p.y, if title { "yes" } else { "NO" }, hovered.len());
}

#[cfg(test)]
mod script_key_tests {
    use super::script_key;
    use egui::Key;

    #[test]
    fn a_key_is_found_by_its_name_in_either_case() {
        assert_eq!(script_key("f"), Some(Key::F));
        assert_eq!(script_key("esc"), Some(Key::Escape));
        assert_eq!(script_key("enter"), Some(Key::Enter));
        assert_eq!(script_key("Enter"), Some(Key::Enter));
        assert_eq!(script_key("tab"), Some(Key::Tab));
        assert_eq!(script_key("space"), Some(Key::Space));
        assert_eq!(script_key("ArrowLeft"), Some(Key::ArrowLeft));
        assert_eq!(script_key("F11"), Some(Key::F11));
        assert_eq!(script_key("nope"), None);
        assert_eq!(script_key(""), None);
    }
}

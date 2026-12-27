//! What clicks and keys ask for: the actions pages queue up, and keyboard shortcuts.

use super::controls::Flash;
use super::{Action, App, Page, palette};

impl App {
    pub(super) fn apply(&mut self, a: Action, _now: f64) {
        match a {
            Action::Go(page) => self.go(page),
            Action::OpenLink(link) => self.open_link(link),
            Action::Seek(at) => self.seek(at),
            Action::Watch(on) => {
                self.watching = on && self.video.is_some();
                if on {
                    self.corner_asked = false;
                    self.settings_open = false;
                }
            }
            Action::Mini(on) => self.mini.request(on),
        }
    }

    pub(super) fn shortcuts(&mut self, ctx: &egui::Context) {
        // Space or the arrows are being picked as a shortcut, not pressed.
        if self.hotkeys.capturing() {
            return;
        }
        let modal_open = self.dialog.is_some() || egui::Popup::is_any_open(ctx) || ctx.memory(|m| m.top_modal_layer()).is_some();
        if !modal_open && !self.palette.is_open() && self.hotkeys.take_open_settings(ctx) {
            if self.mini.target() {
                self.mini.request(false);
            }
            if !self.settings_open || self.watching {
                self.go(Page::Settings);
            }
            return;
        }
        palette::shortcut(self, ctx);
        let typing = ctx.egui_wants_keyboard_input();
        // A link pasted outside a text box opens, as one pasted in the search box does with Enter.
        if !typing
            && !modal_open
            && let Some(link) = ctx.input(|i| crate::link::pasted(&i.events))
        {
            self.actions.push(Action::OpenLink(link));
        }
        // In a text box, Ctrl+arrows move the cursor by lines instead; on a focused button or
        // slider they still change the volume.
        let editing = ctx.text_edit_focused();
        let i = ctx.input(|i| {
            // Once per press, and not with Ctrl+F and the like, which mean something else.
            let k = |key: egui::Key| {
                !typing
                    && i.events.iter().any(|e| matches!(e, egui::Event::Key { key: which, pressed: true, repeat: false, modifiers, .. } if *which == key &&!modifiers.ctrl && !modifiers.alt && !modifiers.command))
            };
            let ctrl = |key| !editing && i.modifiers.ctrl && i.key_pressed(key);
            (
                k(egui::Key::Space),
                (i.pointer.button_pressed(egui::PointerButton::Extra1))
                    || (i.modifiers.alt && i.key_pressed(egui::Key::ArrowLeft)),
                (i.pointer.button_pressed(egui::PointerButton::Extra2))
                    || (i.modifiers.alt && i.key_pressed(egui::Key::ArrowRight)),
                k(egui::Key::M),
                k(egui::Key::F) || k(egui::Key::F11),
                i.key_pressed(egui::Key::Escape),
                ctrl(egui::Key::ArrowUp),
                ctrl(egui::Key::ArrowDown),
                // Once per press: holding it doesn't flip back and forth.
                i.events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::M, pressed: true, repeat: false, modifiers, .. } if modifiers.ctrl)),
                i.modifiers.command && i.key_pressed(egui::Key::Q),
            )
        });
        let (space, back, fwd, mute, full, esc, vol_up, vol_down, mini, quit) = i;
        // ← and → seek, unless something on screen has them: a focused widget moves the
        // focus with them (or its cursor, in a text box), and a menu, a dialog or the
        // palette is in front of the player.
        let covered = self.palette.is_open() || modal_open;
        if !typing && !covered {
            let seeks: Vec<(bool, bool)> = ctx.input(|i| {
                i.events
                    .iter()
                    .filter_map(|e| match e {
                        egui::Event::Key { key: key @ (egui::Key::ArrowLeft | egui::Key::ArrowRight), pressed: true, repeat, modifiers, .. } if modifiers.is_none() => {
                            Some((*key == egui::Key::ArrowLeft, *repeat))
                        }
                        _ => None,
                    })
                    .collect()
            });
            for (back, repeat) in seeks {
                self.seek_by_key(ctx, back, repeat);
            }
        }
        if !typing && !covered && self.video.is_some() {
            self.player_keys(ctx);
        }
        let bare = ctx.input(|i| bare_keys(&i.events, typing, covered));
        if let Some(tenth) = bare.tenth {
            self.seek_to_tenth(ctx, tenth);
        }
        if quit {
            self.quit(ctx);
        }
        if mini {
            self.actions.push(Action::Mini(!self.mini.target()));
        }
        // The mini player has no pages or video to go to, nor does a window on
        // its way back until it's there.
        let (back, fwd, full, esc) = if self.mini.busy() { (false, false, false, false) } else { (back, fwd, full, esc) };
        if space {
            self.flash(if self.playing() || self.buffering() { Flash::Pause } else { Flash::Play });
            self.toggle();
        }
        if back {
            self.nav_back(ctx);
        }
        if fwd {
            self.nav_forward();
        }
        if bare.sidebar && !self.mini.busy() {
            if self.watching {
                self.drawer.toggle();
            } else {
                self.sidebar_collapsed = !self.sidebar_collapsed;
            }
        }
        if bare.watch && !self.mini.busy() {
            self.watching = !self.watching && self.video.is_some();
        }
        if mute {
            self.toggle_mute();
        }
        if full && self.watching {
            self.set_fullscreen(ctx, !self.fullscreen);
        }
        // A menu or dialog that's open takes this Esc for itself.
        if esc && !egui::Popup::is_any_open(ctx) && ctx.memory(|m| m.top_modal_layer()).is_none() {
            if self.watching && self.drawer.open {
                self.drawer.close();
            } else if self.fullscreen {
                self.set_fullscreen(ctx, false);
            } else if self.settings_open && !self.watching {
                // A search first, then Settings itself.
                if self.settings_query.is_empty() {
                    self.settings_open = false;
                } else {
                    self.settings_query.clear();
                }
            } else {
                self.watching = false;
            }
        }
        if vol_up || vol_down {
            self.nudge_volume(vol_up);
            self.flash(Flash::Volume);
        }
    }

    /// YouTube's own keys, for those used to them.
    fn player_keys(&mut self, ctx: &egui::Context) {
        use egui::Key;
        let pressed: Vec<(Key, bool, bool)> = ctx.input(|i| {
            let keys = i.events.iter().filter_map(|e| match e {
                egui::Event::Key { key, pressed: true, repeat, modifiers: m, .. } if !m.ctrl && !m.alt && !m.command && !m.mac_cmd => Some((*key, m.shift, *repeat)),
                _ => None,
            });
            keys.collect()
        });
        for (key, shift, repeat) in pressed {
            match (key, shift) {
                (Key::ArrowUp | Key::ArrowDown, false) if self.shorts.on && self.watching => {
                    if !repeat {
                        self.short_step(key == Key::ArrowDown);
                    }
                }
                // The arrows are the page's own while it's in sight.
                (Key::ArrowUp | Key::ArrowDown, false) if self.watching || self.mini.showing() => {
                    self.nudge_volume(key == Key::ArrowUp);
                    self.flash(Flash::Volume);
                }
                (Key::J | Key::L, false) => {
                    self.skip(key == Key::J);
                    self.flash(if key == Key::J { Flash::Back } else { Flash::On });
                }
                (Key::Plus | Key::Equals, _) => self.nudge_speed(true),
                (Key::Minus, false) => self.nudge_speed(false),
                _ if repeat => {}
                (Key::K, false) => {
                    self.flash(if self.playing() || self.buffering() { Flash::Pause } else { Flash::Play });
                    self.toggle();
                }
                (Key::C, false) => self.toggle_captions(),
                (Key::I, false) if self.mini.target() => self.actions.push(Action::Mini(false)),
                (Key::I, false) if self.watching => self.send_to_corner(),
                (Key::I, false) => self.actions.push(Action::Watch(true)),
                (Key::T, false) if self.watching && !self.fullscreen && !self.shorts.on => self.toggle_wide(),
                (Key::R, false) => self.toggle_loop(),
                (Key::Z, false) if self.watching => self.set_fill(!self.fill),

                (Key::N, true) => self.play_next(),
                (Key::P, true) => self.play_previous(),
                (Key::Period, true) => self.step_speed(true),
                (Key::Comma, true) => self.step_speed(false),
                _ => {}
            }
        }
    }

    /// The picture as wide as the window, or beside what's up next.
    pub(super) fn toggle_wide(&mut self) {
        self.wider = !self.wider;
        self.wide_reading = false;
    }

    /// The video goes on in the corner of the pages, as YouTube's own mini player does. Where it
    /// can't be drawn there, in a window of its own.
    pub(super) fn send_to_corner(&mut self) {
        if cfg!(target_os = "macos") && !crate::shader::can_cut() {
            self.actions.push(Action::Mini(true));
            return;
        }
        (self.watching, self.corner_asked, self.corner_shut) = (false, true, false);
    }

    /// Into the mini player or back. Full screen ends first, a frame ahead.
    pub(super) fn set_mini(&mut self, ctx: &egui::Context, on: bool, now: f64) {
        if on == self.mini.active() {
            return;
        }
        if on && self.fullscreen {
            self.set_fullscreen(ctx, false);
            self.mini.request(true);
            return;
        }
        self.mini.toggle(ctx, now);
    }

    pub(super) fn set_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        self.fullscreen = on;
        // A seek dragged when the view changed under it ends.
        self.seek_drag = None;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
        ctx.request_repaint();
    }

    /// Mute, keeping the volume to go back to, or go back to it.
    pub(super) fn toggle_mute(&mut self) {
        let vol = self.player.volume();
        let back = self.muted_from.take();
        if vol > 0.0 {
            self.muted_from = Some(vol);
            self.player.set_volume(0.0);
        } else {
            self.player.set_volume(back.unwrap_or(0.6));
        }
    }
}

/// N, and 0 to 9, pressed on their own: the video's view open or shut, and a jump to
/// that tenth of it.
#[derive(Debug, Default, PartialEq)]
pub(super) struct BareKeys {
    pub watch: bool,
    /// S: the sidebar in or out.
    pub sidebar: bool,
    pub tenth: Option<u8>,
}

/// The bare N and digit presses in `events`: none with Ctrl, Alt, Shift or Cmd (Ctrl+0 is the
/// zoom), none repeating from a key held down. None while
/// `typing` (a text box, or any widget with the keyboard focus, as for Space) or
/// while something `covered` the player (a menu, a dialog or the palette, as for ← and →).
/// The top row and the number pad both come as `Num0` to `Num9`.
pub(super) fn bare_keys(events: &[egui::Event], typing: bool, covered: bool) -> BareKeys {
    use egui::Key;
    let mut keys = BareKeys::default();
    if typing || covered {
        return keys;
    }
    for e in events {
        let egui::Event::Key { key, pressed: true, repeat: false, modifiers, .. } = e else { continue };
        if !modifiers.is_none() {
            continue;
        }
        let tenth = match key {
            Key::N => {
                keys.watch = true;
                continue;
            }
            Key::S => {
                keys.sidebar = true;
                continue;
            }
            Key::Num0 => 0,
            Key::Num1 => 1,
            Key::Num2 => 2,
            Key::Num3 => 3,
            Key::Num4 => 4,
            Key::Num5 => 5,
            Key::Num6 => 6,
            Key::Num7 => 7,
            Key::Num8 => 8,
            Key::Num9 => 9,
            _ => continue,
        };
        // The last one pressed this frame.
        keys.tenth = Some(tenth);
    }
    keys
}

/// Where a jump to `tenth` (0 to 9) of a `total` seconds long video lands: none for one
/// whose length isn't known.
pub(super) fn tenth_of(tenth: u8, total: f32) -> Option<f32> {
    (tenth <= 9 && total.is_finite() && total > 0.0).then(|| total * f32::from(tenth) / 10.0)
}

#[cfg(test)]
mod bare_key_tests {
    use super::*;
    use egui::{Event, Key, Modifiers};

    fn press(key: Key, modifiers: Modifiers) -> Event {
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    fn bare(key: Key) -> Event {
        press(key, Modifiers::NONE)
    }

    #[test]
    fn n_on_its_own_toggles_the_video() {
        assert_eq!(bare_keys(&[bare(Key::N)], false, false), BareKeys { watch: true, ..Default::default() });
        // Released, or held down: nothing more.
        let release = Event::Key { key: Key::N, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE };
        let held = Event::Key { key: Key::N, physical_key: None, pressed: true, repeat: true, modifiers: Modifiers::NONE };
        assert_eq!(bare_keys(&[release, held], false, false), BareKeys::default());
    }

    #[test]
    fn n_with_a_modifier_is_something_else() {
        for m in [Modifiers::SHIFT, Modifiers::CTRL, Modifiers::ALT, Modifiers::COMMAND, Modifiers::MAC_CMD] {
            assert_eq!(bare_keys(&[press(Key::N, m)], false, false), BareKeys::default(), "{m:?}");
        }
    }

    #[test]
    fn digits_jump_to_their_tenth() {
        let keys = [Key::Num0, Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];
        for (n, key) in keys.into_iter().enumerate() {
            let tenth = bare_keys(&[bare(key)], false, false).tenth;
            assert_eq!(tenth, Some(n as u8));
            assert_eq!(tenth_of(n as u8, 200.0), Some(20.0 * n as f32));
        }
        assert_eq!(tenth_of(0, 200.0), Some(0.0));
        assert_eq!(tenth_of(5, 245.0), Some(122.5));
        assert_eq!(tenth_of(9, 245.0), Some(220.5));
        // The last pressed this frame wins.
        assert_eq!(bare_keys(&[bare(Key::Num3), bare(Key::Num7)], false, false).tenth, Some(7));
    }

    #[test]
    fn digits_with_a_modifier_do_nothing() {
        // Ctrl+0 is the zoom's; Shift+1 is "!" on many layouts.
        for m in [Modifiers::SHIFT, Modifiers::CTRL, Modifiers::ALT, Modifiers::COMMAND] {
            assert_eq!(bare_keys(&[press(Key::Num0, m), press(Key::Num5, m)], false, false), BareKeys::default(), "{m:?}");
        }
    }

    #[test]
    fn no_jump_without_a_length() {
        assert_eq!(tenth_of(5, 0.0), None);
        assert_eq!(tenth_of(5, -1.0), None);
        assert_eq!(tenth_of(5, f32::NAN), None);
        assert_eq!(tenth_of(5, f32::INFINITY), None);
        assert_eq!(tenth_of(10, 200.0), None);
    }

    #[test]
    fn nothing_while_typing_or_covered() {
        let events = [bare(Key::N), bare(Key::Num5)];
        assert_eq!(bare_keys(&events, true, false), BareKeys::default());
        assert_eq!(bare_keys(&events, false, true), BareKeys::default());
        assert_eq!(bare_keys(&events, true, true), BareKeys::default());
    }

    /// The guards as `shortcuts` takes them from egui: a focused text box is typing, and
    /// an open modal covers the player.
    #[test]
    fn egui_reports_the_guards() {
        let ctx = egui::Context::default();
        let typing = |ctx: &egui::Context| ctx.egui_wants_keyboard_input();
        let covered = |ctx: &egui::Context| egui::Popup::is_any_open(ctx) || ctx.memory(|m| m.top_modal_layer()).is_some();
        let mut text = String::new();
        let mut frame = |modal: bool| {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let r = ui.text_edit_singleline(&mut text);
                if !modal {
                    r.request_focus();
                } else {
                    r.surrender_focus();
                    egui::Modal::new(egui::Id::unique("test-modal")).show(ui.ctx(), |ui| ui.label("modal"));
                }
            });
            out.textures_delta.clear();
        };
        frame(false);
        frame(false);
        assert!(typing(&ctx), "a focused text box");
        assert_eq!(bare_keys(&[bare(Key::N), bare(Key::Num1)], typing(&ctx), covered(&ctx)), BareKeys::default());
        frame(true);
        frame(true);
        assert!(covered(&ctx), "an open modal");
        assert_eq!(bare_keys(&[bare(Key::N), bare(Key::Num1)], typing(&ctx), covered(&ctx)), BareKeys::default());
    }
}

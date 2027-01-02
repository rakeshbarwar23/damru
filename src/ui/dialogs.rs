//! Dialogs: questions about themes, and the parts they're made of.

use egui::{Color32, Ui};

use super::{App, Page, widgets};
use crate::account::Edit;
use crate::model::Video;
use crate::theme;

/// A playlist on this Mac, by its number, or one on YouTube, by its id.
#[derive(Clone, PartialEq)]
pub(super) enum Which {
    Here(u64),
    There(String),
}

pub(super) enum Dialog {
    /// Which playlists a video goes in, and the name being typed for a new one.
    Save(Video, String),
    /// A playlist's name: a new one's, or another for the one numbered.
    NamePlaylist(Option<Which>, String),
    DeletePlaylist(Which),
    /// In which quality a video is saved as a file.
    Download(Video),
    ClearHistory,
    SignIn,
}

impl App {
    pub(super) fn draw_dialog(&mut self, ctx: &egui::Context) {
        match self.dialog.take() {
            None => {}
            Some(Dialog::Save(v, name)) => self.save_dialog(ctx, v, name),
            Some(Dialog::Download(v)) => self.download_dialog(ctx, v),
            Some(Dialog::NamePlaylist(which, name)) => self.name_dialog(ctx, which, name),
            Some(Dialog::DeletePlaylist(Which::There(id))) => {
                let name = self.account.list_mut(&id).map(|p| p.name.clone()).unwrap_or_default();
                match question(ctx, &crate::tr!("playlist-delete-title", name = name), crate::tr!("playlist-delete-there"), crate::tr!("playlist-delete"), self.accent_color()) {
                    Some(true) => self.edit_playlists(Edit::Delete { id }),
                    Some(false) => {}
                    None => self.dialog = Some(Dialog::DeletePlaylist(Which::There(id))),
                }
            }
            Some(Dialog::DeletePlaylist(Which::Here(id))) => {
                let name = self.library.playlist(id).map(|p| p.name.clone()).unwrap_or_default();
                match question(ctx, &crate::tr!("playlist-delete-title", name = name), crate::tr!("playlist-delete-desc"), crate::tr!("playlist-delete"), self.accent_color()) {
                    Some(true) => {
                        self.library.delete_playlist(id);
                        if self.page == Page::Playlist(id) {
                            self.page = Page::Playlists;
                        }
                        // Not to be come back to.
                        self.back.retain(|s| s.page != Page::Playlist(id));
                        self.forward.retain(|s| s.page != Page::Playlist(id));
                    }
                    Some(false) => {}
                    None => self.dialog = Some(Dialog::DeletePlaylist(Which::Here(id))),
                }
            }
            Some(Dialog::ClearHistory) => match question(ctx, crate::tr!("history-clear-title"), crate::tr!("history-clear-desc"), crate::tr!("history-clear"), self.accent_color()) {
                Some(true) => self.clear_history(),
                Some(false) => {}
                None => self.dialog = Some(Dialog::ClearHistory),
            },
            Some(Dialog::SignIn) => match question(ctx, crate::tr!("account-ask-title"), crate::tr!("account-ask-desc"), crate::tr!("account-ask-go"), self.accent_color()) {
                Some(true) => self.sign_in(),
                Some(false) => {}
                None => self.dialog = Some(Dialog::SignIn),
            },
        }
    }
}

impl App {
    fn save_dialog(&mut self, ctx: &egui::Context, v: Video, mut name: String) {
        let accent = self.accent_color();
        let online = self.account.on();
        let there = if online { self.playlists_for(&v.id) } else { None };
        let (done, shut) = card(ctx, "save-dialog", crate::tr!("save-to"), |ui| {
            egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 330.0).clamp(80.0, 300.0)).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                if online {
                    match there {
                        None => {
                            ui.add_space(8.0);
                            ui.vertical_centered(widgets::loader);
                        }
                        Some(Err(why)) => {
                            ui.label(egui::RichText::new(why).font(theme::regular(13.5)).color(theme::text_dim()));
                        }
                        Some(Ok(all)) => {
                            for (i, p) in all.iter().enumerate() {
                                if ui.push_id(&p.id, |ui| super::pages::option_row(ui, &p.name, p.has)).inner.clicked() {
                                    // Ticked at once; YouTube is told meanwhile.
                                    if let Some((_, Some(Ok(l)))) = &mut self.account.saving {
                                        l[i].has = !p.has;
                                    }
                                    self.edit_playlists(Edit::Put { id: p.id.clone(), video: v.id.clone(), on: !p.has });
                                }
                            }
                        }
                    }
                    return;
                }
                if super::pages::option_row(ui, crate::tr!("liked"), self.library.likes(&v.id)).clicked() {
                    self.toggle_like(&v);
                }
                let lists: Vec<(u64, String, bool)> = self.library.playlists.iter().map(|p| (p.id, p.name.clone(), p.videos.iter().any(|o| o.id == v.id))).collect();
                for (id, name, on) in lists {
                    if ui.push_id(id, |ui| super::pages::option_row(ui, &name, on)).inner.clicked() {
                        self.library.toggle_in(id, &v);
                    }
                }
            });
            ui.add_space(16.0);
            let typed = text_field(ui, crate::tr!("playlist-new"), &mut name, false, crate::tr!("playlist-name"));
            let enter = typed.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.add_space(20.0);
            // Ticks count at once, so there's nothing to cancel.
            let named = !name.trim().is_empty();
            let (ok, _, done) = dialog_buttons_or(ui, crate::tr!("playlist-create"), None, crate::tr!("save-done"), named, accent);
            if named && (ok || enter) {
                if online {
                    self.edit_playlists(Edit::New { name: std::mem::take(&mut name), videos: vec![v.id.clone()] });
                    return true;
                }
                let id = self.library.new_playlist(&name);
                self.library.toggle_in(id, &v);
                name.clear();
                return false;
            }
            done
        });
        if !done && !shut {
            self.dialog = Some(Dialog::Save(v, name));
        } else {
            // Asked afresh the next time.
            self.account.saving = None;
        }
    }

    fn name_dialog(&mut self, ctx: &egui::Context, which: Option<Which>, mut name: String) {
        let accent = self.accent_color();
        let title = if which.is_some() { crate::tr!("playlist-rename") } else { crate::tr!("playlist-new") };
        let ((ok, cancel), shut) = card(ctx, "name-dialog", title, |ui| {
            let typed = text_field(ui, crate::tr!("playlist-name"), &mut name, false, "");
            let enter = typed.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            // Ready to type in as it opens.
            let id = typed.id.with("seen");
            let pass = ui.ctx().cumulative_pass_nr();
            let last = ui.data_mut(|d| std::mem::replace(d.get_temp_mut_or_default::<u64>(id), pass));
            if last + 2 < pass {
                typed.request_focus();
            }
            ui.add_space(22.0);
            let named = !name.trim().is_empty();
            let (ok, _, cancel) = dialog_buttons(ui, if which.is_some() { crate::tr!("playlist-rename") } else { crate::tr!("playlist-create") }, None, named, accent);
            (named && (ok || enter), cancel)
        });
        if ok {
            match which {
                Some(Which::Here(id)) => self.library.rename_playlist(id, &name),
                Some(Which::There(id)) => self.edit_playlists(Edit::Rename { id, name }),
                None if self.account.on() => self.edit_playlists(Edit::New { name, videos: Vec::new() }),
                None => {
                    let id = self.library.new_playlist(&name);
                    self.actions.push(super::Action::Go(Page::Playlist(id)));
                }
            }
        } else if !cancel && !shut {
            self.dialog = Some(Dialog::NamePlaylist(which, name));
        }
    }
}

/// A dialog's card with `heading` and what `add` puts in it: that, and whether it was closed.
pub(super) fn card<R>(ctx: &egui::Context, id: &str, heading: &str, add: impl FnOnce(&mut Ui) -> R) -> (R, bool) {
    let id = egui::Id::unique(id);
    widgets::modal_extras(ctx, id);
    let modal = egui::Modal::new(id).frame(surface()).backdrop_color(theme::shade(0.55)).show(ctx, |ui| {
        ui.set_width(440.0_f32.min(ctx.content_rect().width() - 48.0));
        egui::Frame::new().inner_margin(egui::Margin { left: 26, right: 26, top: 24, bottom: 22 }).show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            ui.label(egui::RichText::new(heading).font(theme::bold(22.0)).color(theme::text()));
            ui.add_space(16.0);
            add(ui)
        }).inner
    });
    let shut = dismissed(&modal);
    (modal.inner, shut)
}

/// Lines between parts of the card.
fn rule_color() -> Color32 {
    if theme::light() { Color32::from_gray(222) } else { Color32::from_gray(44) }
}

pub(super) fn surface() -> egui::Frame {
    let look = &crate::preset::active().app;
    // A theme's own dialog fill; see-through only when what's behind is really frosted.
    let wanted = look.menu_look.dialog_alpha.unwrap_or(look.menu_look.alpha);
    let alpha = if look.glass.dialog.is_some() && crate::shader::glass_ready() { wanted } else { wanted.max(0.85) };
    let dark = crate::preset::colour(&look.menu_color).map_or(Color32::from_gray(28), |c| theme::with_alpha(c, alpha));
    egui::Frame::new()
        .fill(if theme::light() { theme::surface_fill() } else { dark })
        .stroke(if look.dialog_bottom_line { egui::Stroke::NONE } else { egui::Stroke::new(1.0, rule_color()) })
        .corner_radius(theme::menu_radius())
        .shadow(egui::epaint::Shadow { offset: [0, 24], blur: 70, spread: 0, color: theme::shade(0.55) })
}

fn field_label(ui: &mut Ui, label: &str) {
    ui.label(egui::RichText::new(label).font(theme::semibold(13.0)).color(theme::text_dim()));
    ui.add_space(8.0);
}

/// A labelled text box on a glass fill, as in Settings.
pub(super) fn text_field(ui: &mut Ui, label: &str, text: &mut String, multiline: bool, hint: &str) -> egui::Response {
    use egui::{Sense, vec2};
    field_label(ui, label);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), if multiline { 96.0 } else { 42.0 }), Sense::hover());
    // Painted first, so the text box draws over it.
    let bg = ui.painter().add(egui::Shape::Noop);
    let inner = rect.shrink2(vec2(14.0, if multiline { 10.0 } else { 4.0 }));
    let edit = if multiline { egui::TextEdit::multiline(text).desired_rows(4) } else { egui::TextEdit::singleline(text).align(egui::Align2::LEFT_CENTER) };
    let resp = ui.put(
        inner,
        edit.hint_text(egui::RichText::new(hint).color(theme::text_faint())).font(theme::regular(14.0)).frame(egui::Frame::NONE).desired_width(inner.width()),
    );
    let focus = theme::anim_bool(ui.ctx(), resp.id.with("focus"), resp.has_focus(), 0.15);
    ui.painter().set(bg, egui::Shape::Vec(vec![
        egui::Shape::rect_filled(rect, theme::corner(10.0), theme::glass(0.08 + 0.03 * focus)),
        egui::Shape::rect_stroke(rect, theme::corner(10.0), egui::Stroke::new(1.0, theme::glass(0.06 + 0.18 * focus)), egui::StrokeKind::Inside),
    ]));
    resp
}

fn dialog_buttons(ui: &mut Ui, primary: &str, middle: Option<&str>, enabled: bool, accent: Color32) -> (bool, bool, bool) {
    dialog_buttons_or(ui, primary, middle, crate::tr!("ui-cancel"), enabled, accent)
}

/// `dialog_buttons`, with what its Cancel says.
pub(super) fn dialog_buttons_or(ui: &mut Ui, primary: &str, middle: Option<&str>, other: &str, enabled: bool, accent: Color32) -> (bool, bool, bool) {
    use egui::{Sense, vec2};
    let (mut ok, mut middle_clicked, mut cancel) = (false, false, false);
    // Just the buttons' height: in a window with room below, a layout given all of it
    // would center the row in that room.
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 38.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let fg = theme::on_fill(accent);
        let g = ui.painter().layout_no_wrap(primary.to_owned(), theme::semibold(14.0), fg);
        let (rect, resp) = ui.allocate_exact_size(vec2(g.size().x + 40.0, 38.0), if enabled { Sense::click() } else { Sense::hover() });
        let resp = widgets::named(resp, primary);
        let resp = if enabled { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
        let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered() && enabled, 0.15);
        let fill = theme::lerp_color(accent, Color32::WHITE, 0.12 * h);
        ui.painter().rect_filled(rect, 19.0, theme::with_alpha(fill, if enabled { 1.0 } else { 0.35 }));
        ui.painter().galley_with_override_text_color(rect.center() - g.size() / 2.0, g, theme::with_alpha(fg, if enabled { 1.0 } else { 0.6 }));
        ok = resp.clicked();
        if let Some(pill) = middle {
            middle_clicked = widgets::pill(ui, pill, None, false).clicked();
        }
        cancel = widgets::pill(ui, other, None, false).clicked();
    });
    (ok, middle_clicked, cancel)
}

/// A question that isn't about deleting anything, as a modal card with its answer in the
/// accent: Some(true) yes, Some(false) cancel, None still open.
fn question(ctx: &egui::Context, heading: &str, body: &str, label: &str, accent: Color32) -> Option<bool> {
    let id = egui::Id::unique("confirm-question");
    widgets::modal_extras(ctx, id);
    let modal = egui::Modal::new(id).frame(surface()).backdrop_color(theme::shade(0.55)).show(ctx, |ui| {
        ui.set_width(440.0_f32.min(ctx.content_rect().width() - 48.0));
        egui::Frame::new().inner_margin(egui::Margin { left: 26, right: 26, top: 24, bottom: 22 }).show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            ui.label(egui::RichText::new(heading).font(theme::bold(22.0)).color(theme::text()));
            ui.add_space(18.0);
            ui.add(egui::Label::new(egui::RichText::new(body).font(theme::regular(14.0)).color(theme::text_dim())).wrap().selectable(true));
            ui.add_space(22.0);
            let (ok, _, cancel) = dialog_buttons(ui, label, None, true, accent);
            (ok, cancel)
        }).inner
    });
    let (ok, cancel) = modal.inner;
    if ok {
        Some(true)
    } else if cancel || modal.should_close() {
        Some(false)
    } else {
        None
    }
}

/// Whether `modal` was closed without an answer. Escape is for the one on top only: under
/// another, it stays.
fn dismissed<T>(modal: &egui::ModalResponse<T>) -> bool {
    modal.should_close() || modal.is_top_modal && modal.response.ctx.input(|i| i.key_pressed(egui::Key::Escape))
}

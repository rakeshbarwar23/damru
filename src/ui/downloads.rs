//! Saving a video as a file: which quality, asked in a dialog, and the page with all of them.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use egui::{Color32, Rect, Sense, Ui, pos2, vec2};

use super::dialogs::Dialog;
use super::yours::{nothing, title_row};
use super::{App, videos, widgets};
use crate::backend::Req;
use crate::downloads::{Downloads, Item, Offer, State, Want};
use crate::model::Video;
use crate::theme::{self, icon};

/// What there is, or why it couldn't be had.
type Offers = Result<Vec<Offer>, String>;

pub(super) struct Saving {
    pub all: Downloads,
    /// The folder they go in, if it's not the usual one.
    pub dir: Option<PathBuf>,
    /// What the video asked about can be saved as, once YouTube has said.
    offers: Option<(String, Option<Offers>)>,
    /// The folder picked, handed over by the picker's thread.
    picked: Arc<Mutex<Option<PathBuf>>>,
}

impl Saving {
    pub fn load(backend: &crate::backend::Backend, get: &dyn Fn(&str) -> Option<String>) -> Self {
        Self { all: Downloads::load(backend), dir: get("download_dir").filter(|d| !d.is_empty()).map(PathBuf::from), offers: None, picked: Default::default() }
    }

    pub fn folder(&self) -> PathBuf {
        self.dir.clone().unwrap_or_else(|| {
            let dirs = directories::UserDirs::new();
            dirs.as_ref().and_then(|d| d.download_dir()).map(PathBuf::from).unwrap_or_else(|| dirs.map_or_else(std::env::temp_dir, |d| d.home_dir().to_owned()))
        })
    }

    pub fn on_offers(&mut self, id: &str, found: Offers) {
        if let Some((_, slot)) = self.offers.as_mut().filter(|(asked, _)| asked == id) {
            *slot = Some(found);
        }
    }
}

/// "1.2 GB".
fn size(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    if mb >= 1000.0 { format!("{:.1} GB", mb / 1000.0) } else if mb >= 10.0 { format!("{mb:.0} MB") } else { format!("{mb:.1} MB") }
}

fn offer_name(o: &Offer) -> String {
    match o.want {
        Want::Full => crate::tr!("download-full", quality = o.name.as_str()),
        Want::Lines(_) => o.name.clone(),
        Want::Sound => crate::tr!("download-sound").to_owned(),
    }
}

impl App {
    pub(super) fn ask_download(&mut self, v: Video) {
        // One that failed is asked about again.
        if self.saving.offers.as_ref().is_none_or(|(id, found)| *id != v.id || matches!(found, Some(Err(_)))) {
            self.saving.offers = Some((v.id.clone(), None));
            self.backend.request(Req::Offers { id: v.id.clone() });
        }
        self.dialog = Some(Dialog::Download(v));
    }

    pub(super) fn download_dialog(&mut self, ctx: &egui::Context, v: Video) {
        let accent = self.accent_color();
        let offers = self.saving.offers.as_ref().filter(|(id, _)| *id == v.id).and_then(|(_, found)| found.clone());
        let mut want = None;
        let (cancel, shut) = super::dialogs::card(ctx, "download-dialog", crate::tr!("download-title"), |ui| {
            ui.add(egui::Label::new(egui::RichText::new(&v.title).font(theme::regular(14.0)).color(theme::text_dim())).truncate());
            ui.add_space(14.0);
            match &offers {
                None => {
                    ui.add_space(20.0);
                    ui.vertical_centered(widgets::loader);
                    ui.add_space(20.0);
                }
                Some(Err(why)) => {
                    ui.add(egui::Label::new(egui::RichText::new(why).font(theme::regular(14.0)).color(theme::text_dim())).wrap());
                }
                Some(Ok(all)) => {
                    egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 300.0).clamp(120.0, 420.0)).show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        for (i, o) in all.iter().enumerate() {
                            if ui.push_id(i, |ui| offer_row(ui, o, accent)).inner {
                                want = Some(o.want);
                            }
                        }
                    });
                    if all.iter().any(|o| !o.plain) {
                        ui.add_space(12.0);
                        ui.add(egui::Label::new(egui::RichText::new(crate::tr!("download-not-plain")).font(theme::regular(12.5)).color(theme::text_dim())).wrap());
                    }
                }
            }
            ui.add_space(20.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| widgets::pill(ui, crate::tr!("ui-cancel"), None, false).clicked()).inner
        });
        if let Some(want) = want {
            let new = self.saving.all.start(v, want, self.saving.folder());
            self.toast(if new { crate::tr!("download-started") } else { crate::tr!("download-already") });
        } else if !cancel && !shut {
            self.dialog = Some(Dialog::Download(v));
        }
    }

    /// Says what's done, and takes the folder picked. Every frame.
    pub(super) fn downloads_tick(&mut self) {
        if let Some(said) = self.saving.all.news().pop() {
            self.toast(said);
        }
        let picked = self.saving.picked.lock().unwrap().take();
        if picked.is_some() {
            self.saving.dir = picked;
        }
    }

    /// Settings › Playback: the folder, picked on a thread of its own.
    pub(super) fn pick_download_folder(&self, ctx: &egui::Context) {
        let (slot, ctx, from) = (self.saving.picked.clone(), ctx.clone(), self.saving.folder());
        std::thread::spawn(move || {
            let dialog = rfd::FileDialog::new().set_title(crate::tr!("settings-download-folder")).set_directory(from);
            if let Some(dir) = super::picking(|| dialog.pick_folder()) {
                *slot.lock().unwrap() = Some(dir);
                ctx.request_repaint();
            }
        });
    }
}

/// A quality with how large it gets: whether it was picked. The best stands out.
fn offer_row(ui: &mut Ui, o: &Offer, accent: Color32) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
    let label = offer_name(o);
    let resp = widgets::named(resp, &label).on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
    let best = o.want == Want::Full;
    ui.painter().rect_filled(rect, 10.0, theme::glass(if best { 0.09 } else { 0.04 } + 0.07 * h));
    let glyph = if o.want == Want::Sound { icon::VOLUME_2 } else { icon::DOWNLOAD };
    widgets::icon_at(ui, pos2(rect.left() + 22.0, rect.center().y), glyph, 17.0, if best { accent } else { theme::text_dim() });
    let font = if best { theme::semibold(14.5) } else { theme::regular(14.5) };
    let said = widgets::text_at(ui, pos2(rect.left() + 42.0, rect.center().y - 9.5), &label, font, theme::text(), rect.width() - 150.0);
    if !o.plain {
        ui.painter().text(pos2(said.right() + 6.0, rect.center().y), egui::Align2::LEFT_CENTER, "*", theme::regular(14.0), theme::text_dim());
    }
    if let Some(b) = o.bytes {
        ui.painter().text(pos2(rect.right() - 14.0, rect.center().y), egui::Align2::RIGHT_CENTER, size(b), theme::regular(13.5), theme::text_dim());
    }
    widgets::focus_ring(ui, &resp, rect, 10.0);
    resp.clicked()
}

// ------------------------------------------------------------------------------ the page

/// What was asked of one of them.
enum Asked {
    Open(PathBuf),
    Show(PathBuf),
    Stop(u64),
    Go(u64),
    Forget(u64),
    Watch(Video),
}

pub(super) fn page(app: &mut App, ui: &mut Ui) {
    title_row(ui, crate::tr!("downloads"));
    let items = app.saving.all.items();
    if items.is_empty() {
        return nothing(ui, icon::DOWNLOAD, crate::tr!("downloads-empty"), crate::tr!("downloads-empty-desc"));
    }
    ui.add_space(18.0);
    let accent = app.accent_color();
    let mut asked = None;
    for i in &items {
        asked = ui.push_id(i.key, |ui| row(ui, i, accent)).inner.or(asked);
        ui.add_space(10.0);
    }
    let all = &app.saving.all;
    match asked {
        Some(Asked::Stop(k)) => all.stop(k),
        Some(Asked::Go(k)) => all.go(k),
        Some(Asked::Forget(k)) => all.forget(k),
        Some(Asked::Watch(v)) => videos::Pick::Play(v).run(app),
        Some(Asked::Open(f) | Asked::Show(f)) if !f.exists() => app.toast(crate::tr!("download-gone")),
        Some(Asked::Open(f)) => {
            // Not both at once.
            app.player.pause();
            crate::open::path(&f);
        }
        Some(Asked::Show(f)) => crate::open::show(&f),
        None => {}
    }
}

fn row(ui: &mut Ui, i: &Item, accent: Color32) -> Option<Asked> {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 92.0), Sense::click());
    if !ui.is_rect_visible(rect) {
        return None;
    }
    let mut asked = None;
    let resp = widgets::named(resp, &i.video.title).on_hover_cursor(egui::CursorIcon::PointingHand);
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
    ui.painter().rect_filled(rect, 12.0, theme::glass(0.03 + 0.04 * h));
    widgets::focus_ring(ui, &resp, rect, 12.0);
    if resp.clicked() {
        asked = Some(i.file.clone().filter(|_| i.state == State::Done).map_or_else(|| Asked::Watch(i.video.clone()), Asked::Open));
    }
    let thumb = Rect::from_min_size(rect.min + vec2(8.0, 8.0), vec2(135.0, 76.0));
    widgets::paint_thumb(ui, thumb, &i.video.thumbs, theme::thumb_radius(), (thumb.width() * ui.ctx().pixels_per_point()) as u32);

    let mut x = rect.right() - 30.0;
    let mut button = |glyph: char, name: &str, a: Asked| {
        let r = Rect::from_center_size(pos2(x, rect.center().y), vec2(34.0, 34.0));
        x -= 40.0;
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt(name).max_rect(r));
        if widgets::icon_button(&mut child, glyph, 18.0, name, false).clicked() {
            asked = Some(a);
        }
    };
    if i.busy() {
        button(icon::X, crate::tr!("download-stop"), Asked::Stop(i.key));
    } else {
        button(icon::X, crate::tr!("download-forget"), Asked::Forget(i.key));
        match &i.file {
            Some(f) if i.state == State::Done => button(icon::FOLDER_OPEN, crate::tr!("download-show"), Asked::Show(f.clone())),
            _ => button(icon::REFRESH, crate::tr!("download-go-on"), Asked::Go(i.key)),
        }
    }
    let (left, right) = (thumb.right() + 16.0, x + 10.0);
    let w = (right - left).max(40.0);
    widgets::text_at(ui, pos2(left, rect.top() + 13.0), &i.video.title, theme::semibold(14.5), theme::text(), w);
    widgets::text_at(ui, pos2(left, rect.top() + 34.0), &i.video.channel, theme::regular(13.0), theme::text_dim(), w);
    widgets::text_at(ui, pos2(left, rect.top() + 54.0), &status(i), theme::regular(13.0), if matches!(i.state, State::Failed(_)) { theme::RED } else { theme::text_dim() }, w);
    if matches!(i.state, State::Going | State::Joining) {
        let line = Rect::from_min_size(pos2(left, rect.bottom() - 14.0), vec2(w, 4.0));
        ui.painter().rect_filled(line, 2.0, theme::glass(0.12));
        let part = ui.ctx().animate_value_with_time(resp.id.with("part"), i.part, 0.3);
        ui.painter().rect_filled(line.with_max_x(line.left() + line.width() * part), 2.0, accent);
    }
    asked
}

/// "1080p60 · 42% · 12.3 MB/s".
fn status(i: &Item) -> String {
    let quality = if i.want == Want::Sound { crate::tr!("download-sound") } else { &i.quality };
    let now = match &i.state {
        State::Waiting => crate::tr!("download-waiting").to_owned(),
        State::Going if i.rate > 0.0 => format!("{:.0}% · {}/s", i.part * 100.0, size(i.rate as u64)),
        State::Going => format!("{:.0}%", i.part * 100.0),
        State::Joining => crate::tr!("download-joining").to_owned(),
        State::Done => size(i.bytes),
        State::Stopped => crate::tr!("download-stopped").to_owned(),
        State::Failed(why) => return why.clone(),
    };
    if quality.is_empty() { now } else { format!("{quality} · {now}") }
}

/// In the sidebar, on the row of the downloads: how far they are, as a ring.
pub(super) fn ring(ui: &Ui, app: &App, at: egui::Pos2) {
    let Some((_, part)) = app.saving.all.going() else { return };
    let ring = egui::Stroke::new(2.0, theme::glass(0.18));
    ui.painter().circle_stroke(at, 7.0, ring);
    let to = std::f32::consts::TAU * part.clamp(0.02, 1.0);
    let points = (0..=32).map(|n| at + 7.0 * egui::Vec2::angled(-std::f32::consts::FRAC_PI_2 + to * n as f32 / 32.0)).collect();
    ui.painter().add(egui::Shape::line(points, egui::Stroke::new(2.0, app.accent_color())));
}

pub(super) fn settings(app: &mut App, ui: &mut Ui) {
    super::pages::settings_section(ui, crate::tr!("downloads"), None, None, |ui| {
        let folder = app.saving.folder();
        super::pages::setting_row(ui, crate::tr!("settings-download-folder"), Some(&folder.display().to_string()), |ui| {
            if widgets::pill(ui, crate::tr!("settings-download-change"), None, false).clicked() {
                app.pick_download_folder(ui.ctx());
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::size;

    #[test]
    fn sizes_are_short() {
        assert_eq!([size(1_234_567), size(45_600_000), size(1_250_000_000)], ["1.2 MB", "46 MB", "1.2 GB"]);
    }
}

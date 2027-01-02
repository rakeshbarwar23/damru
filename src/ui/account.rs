//! The Google account in the interface: signing in and out, whose it is, and YouTube's lists
//! for it on Home. What's followed and liked on this Mac stays here too, signed in or not.

use egui::{Color32, Rect, RichText, Sense, Ui, Vec2, pos2, vec2};

use super::dialogs::{Dialog, Which};
use super::widgets::{self, named};
use super::yours::{Card, Chip, again_button, chip, chip_w, nothing, playlist_cards, title_row};
use super::{Action, App, Page, videos};
use crate::account::{Edit, Playlist, Shelf, Who};
use crate::backend::{AskAccount, Req, SaidAccount};
use crate::browse::Channel;
use crate::theme::{self, icon};

/// Home's lists are asked for again once this old, seconds.
const OLD: f64 = 30.0 * 60.0;

/// Playlists, or why they couldn't be had.
type Lists = Result<Vec<Playlist>, String>;

pub(super) struct Account {
    pub who: Option<Who>,
    /// The others signed in, to change to.
    pub others: Vec<Who>,
    /// Another is being changed to.
    pub switching: bool,
    /// The sign-in window is up, or what it gave is being looked at.
    pub signing: bool,
    /// Set by the sign-in window's thread as it's closed.
    shut: std::sync::Arc<std::sync::atomic::AtomicBool>,
    /// YouTube wants it signed in again.
    pub expired: bool,
    importing: bool,
    /// Follows and likes go to YouTube too.
    pub tell: bool,
    /// History, liked videos and the like show what's on this Mac, not on YouTube.
    pub here: bool,
    /// Subscriptions shows the channels, not their new videos.
    pub channels: bool,
    /// The playlists, once they're here, and whether they're on their way or out of date.
    pub lists: Option<Lists>,
    pub lists_asked: bool,
    pub lists_old: bool,
    /// The video being put in playlists, and the ones there are for it.
    pub saving: Option<(String, Option<Lists>)>,
    /// This time the subscriptions come without a word about them.
    quiet: bool,
}

impl Account {
    pub fn load(get: &dyn Fn(&str) -> Option<String>) -> Self {
        Self {
            who: get("account").and_then(|j| serde_json::from_str(&j).ok()),
            // Dev hook: FLICK_ACCOUNTS, as they're kept.
            others: super::dev_var("FLICK_ACCOUNTS").map(str::to_owned).or_else(|| get("accounts")).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default(),
            switching: false,
            signing: false,
            shut: Default::default(),
            expired: false,
            importing: false,
            tell: get("tell_youtube").is_none_or(|v| v == "1"),
            here: false,
            channels: false,
            lists: None,
            lists_asked: false,
            lists_old: false,
            saving: None,
            quiet: false,
        }
    }

    /// Signed in, as far as is known.
    pub fn on(&self) -> bool {
        self.who.is_some() && !self.expired
    }

    fn busy(&self) -> bool {
        self.signing || self.switching
    }

    /// Its lists on YouTube are what's shown.
    pub fn shows(&self) -> bool {
        self.on() && !self.here
    }

    fn list(&self, id: &str) -> Option<&Playlist> {
        self.lists.as_ref()?.as_ref().ok()?.iter().find(|p| p.id == id)
    }

    pub fn list_mut(&mut self, id: &str) -> Option<&mut Playlist> {
        self.lists.as_mut()?.as_mut().ok()?.iter_mut().find(|p| p.id == id)
    }
}

impl App {
    /// At the start: whether last time's sign-in still counts.
    pub(super) fn load_account(&mut self) {
        if self.account.who.is_some() || (cfg!(debug_assertions) && super::dev_var("FLICK_COOKIE").is_some()) {
            self.backend.request(Req::Account(AskAccount::Load(self.account.who.as_ref().map_or(String::new(), |w| w.id().to_owned()))));
        }
    }

    pub(super) fn sign_in(&mut self) {
        if !std::mem::replace(&mut self.account.signing, true) {
            let shut = self.account.shut.clone();
            self.backend.sign_in(move || shut.store(true, std::sync::atomic::Ordering::Relaxed));
        }
    }

    pub(super) fn sign_out(&mut self) {
        self.backend.request(Req::Account(AskAccount::SignOut));
        self.leave_account();
        self.account.who = None;
        self.toast(crate::tr!("account-signed-out"));
    }

    /// Goes over to another of the accounts signed in.
    pub(super) fn switch_account(&mut self, id: &str) {
        if !self.account.busy() {
            self.account.switching = true;
            self.backend.request(Req::Account(AskAccount::Switch(id.to_owned())));
        }
    }

    /// Nothing of the account's in use so far stays in sight.
    fn leave_account(&mut self) {
        // Told for the one it was watched as.
        if let Some(last) = self.viewing_over() {
            self.backend.request(Req::Account(last));
        }
        (self.account.expired, self.account.importing, self.account.lists_asked) = (false, false, false);
        (self.account.lists, self.account.saving, self.account.here, self.watched) = (None, None, false, None);
        self.lists.retain(|(p, _)| !matches!(p, Page::Shelf(_) | Page::Online(_)));
        if matches!(self.page, Page::Shelf(_) | Page::Online(_)) {
            self.page = Page::Home;
        }
        let gone = |p: &Page| matches!(p, Page::Shelf(_) | Page::Online(_));
        self.back.retain(|s| !gone(&s.page));
        self.forward.retain(|s| !gone(&s.page));
    }

    /// Follows here every channel subscribed to there.
    pub(super) fn import_subscriptions(&mut self) {
        if self.account.on() && !std::mem::replace(&mut self.account.importing, true) {
            self.backend.request(Req::Account(AskAccount::Subscriptions));
        }
    }

    /// Once a frame: the sign-in window may have been closed.
    pub(super) fn account_tick(&mut self) {
        if self.account.shut.swap(false, std::sync::atomic::Ordering::Relaxed) {
            self.account.signing = false;
        }
    }

    pub(super) fn on_account(&mut self, said: SaidAccount) {
        match said {
            SaidAccount::Who(Ok(who)) => {
                let new = std::mem::take(&mut self.account.signing);
                let other = std::mem::take(&mut self.account.switching) || new;
                if other {
                    self.toast(crate::tr!("account-signed-in", name = who.name.as_str()));
                    self.leave_account();
                    self.account.others.extend(self.account.who.take());
                    self.account.others.retain(|o| o.id() != who.id());
                }
                (self.account.who, self.account.expired) = (Some(who), false);
                // Whether this one likes the video and subscribes to its channel.
                if let Some(id) = self.current_id().filter(|_| other).map(str::to_owned) {
                    self.ask_details(&id);
                }
                // Changed on a phone since, they're changed here.
                self.import_subscriptions();
                self.account.quiet = !new;
                self.ask_playlists();
            }
            SaidAccount::Who(Err(why)) => {
                // At the start with no network, it's the one it was.
                if std::mem::take(&mut self.account.signing) | std::mem::take(&mut self.account.switching) {
                    self.toast(crate::tr!("account-failed", error = why));
                }
            }
            SaidAccount::Expired => {
                self.account.importing = false;
                let signing = std::mem::take(&mut self.account.signing);
                if signing || (self.account.who.is_some() && !std::mem::replace(&mut self.account.expired, true)) {
                    self.toast(crate::tr!("account-expired"));
                }
            }
            SaidAccount::Subscriptions(found) => {
                self.account.importing = false;
                let quiet = std::mem::take(&mut self.account.quiet);
                match found {
                    Ok(all) => {
                        let new = self.library.match_subscriptions(&all);
                        if !quiet {
                            self.toast(crate::tr!("account-imported", count = new));
                        }
                    }
                    Err(why) if quiet => log::warn!("subscriptions: {why}"),
                    Err(why) => self.toast(crate::tr!("account-not-imported", error = why)),
                }
            }
            SaidAccount::Watching { ask, viewing } => self.on_watching(ask, viewing),
            said @ (SaidAccount::Playlists(_) | SaidAccount::PlaylistsFor(..) | SaidAccount::Edited(..)) => self.on_playlists(said),
            SaidAccount::NotTold(why) => self.toast(crate::tr!("account-not-told", error = why)),
        }
    }

    /// Follows or likes on YouTube too, when that's wanted.
    pub(super) fn tell_youtube(&mut self, what: AskAccount) {
        if self.account.on() && self.account.tell {
            self.backend.request(Req::Account(what));
        }
    }

    pub(super) fn toggle_like(&mut self, v: &crate::model::Video) {
        self.library.toggle_like(v);
        let on = self.library.likes(&v.id);
        self.tell_youtube(AskAccount::Like { id: v.id.clone(), on });
        if self.page != Page::Liked {
            self.drop_list(&Page::Shelf(Shelf::Liked));
        }
    }

    pub(super) fn ask_playlists(&mut self) {
        if self.account.on() && !std::mem::replace(&mut self.account.lists_asked, true) {
            self.account.lists_old = false;
            self.backend.request(Req::Account(AskAccount::Playlists));
        }
    }

    pub(super) fn edit_playlists(&mut self, edit: Edit) {
        self.backend.request(Req::Account(AskAccount::Edit(edit)));
    }

    /// The playlists `video` can go in, asked for the first time.
    pub(super) fn playlists_for(&mut self, video: &str) -> Option<Lists> {
        match &self.account.saving {
            Some((id, lists)) if id == video => lists.clone(),
            _ => {
                self.account.saving = Some((video.to_owned(), None));
                self.backend.request(Req::Account(AskAccount::PlaylistsFor(video.to_owned())));
                None
            }
        }
    }

    pub(super) fn tell_follow(&mut self, c: &Channel) {
        let on = self.library.follows(&c.id);
        if self.account.on() && self.account.tell {
            self.library.mark_there(&c.id);
        }
        self.tell_youtube(AskAccount::Subscribe { id: c.id.clone(), on });
    }
}

/// The account's round picture, or a figure without one.
fn face(ui: &Ui, center: egui::Pos2, d: f32, who: Option<&Who>, color: Color32) {
    match who {
        None => widgets::icon_at(ui, center, icon::PERSON, 19.0, color),
        Some(w) => {
            let r = Rect::from_center_size(center, Vec2::splat(d));
            let first = w.name.chars().next().unwrap_or('?').to_uppercase().to_string();
            ui.painter().circle_filled(center, d / 2.0, theme::glass_panel(0.18));
            ui.painter().text(center, egui::Align2::CENTER_CENTER, first, theme::semibold(d * 0.5), theme::text());
            if let Some(url) = &w.photo {
                widgets::paint_when_ready(ui, &crate::model::sized_for(url, 88, false), r, d / 2.0, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)));
            }
        }
    }
}

/// The sidebar's row for it. `icon_x`: where its icons are from its left; `a`: how much its
/// labels show.
pub(super) fn sidebar_row(app: &mut App, ui: &mut Ui, h: f32, icon_x: f32, a: f32) {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
    let who = app.account.who.clone();
    let label = match &who {
        _ if app.account.signing => crate::tr!("account-signing").to_owned(),
        _ if app.account.switching => crate::tr!("account-switching").to_owned(),
        Some(_) if app.account.expired => crate::tr!("account-again").to_owned(),
        Some(w) => w.name.clone(),
        None if !app.account.others.is_empty() => crate::tr!("account-choose").to_owned(),
        None => crate::tr!("account-sign-in").to_owned(),
    };
    let mut resp = named(resp, &label).on_hover_cursor(egui::CursorIcon::PointingHand);
    if a <= 0.0 {
        resp = widgets::side_tip(resp, &label);
    }
    let over = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
    ui.painter().rect_filled(rect, (app.look().chrome.radius * 0.6).clamp(4.0, 16.0), theme::glass(0.07 * over));
    let fg = theme::lerp_color(theme::text_dim(), theme::text(), over);
    face(ui, pos2(rect.left() + icon_x, rect.center().y), 26.0, who.as_ref(), fg);
    if a > 0.0 {
        let g = widgets::galley(ui, &label, theme::regular(15.0), Color32::PLACEHOLDER, rect.width() - 60.0);
        ui.painter().galley(pos2(rect.left() + 48.0, rect.center().y - g.size().y / 2.0), g, theme::with_alpha(fg, a));
    }
    if app.account.busy() {
        return;
    }
    if who.is_none() && app.account.others.is_empty() {
        if resp.clicked() {
            app.dialog = Some(Dialog::SignIn);
        }
        return;
    }
    let (on, others) = (app.account.on(), app.account.others.clone());
    let mut did = None;
    let mut to = None;
    widgets::menu_popup(&resp).align(egui::RectAlign::TOP_START).show(|ui| {
        widgets::menu_body(ui, 210.0);
        if let Some(w) = &who {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
            widgets::text_at(ui, r.min + vec2(12.0, 5.0), &w.name, theme::semibold(14.0), theme::text(), r.width() - 24.0);
            widgets::text_at(ui, r.min + vec2(12.0, 24.0), &w.handle, theme::regular(12.5), theme::text_dim(), r.width() - 24.0);
        }
        for o in &others {
            if other_row(ui, o) {
                to = Some(o.id().to_owned());
                ui.close();
            }
        }
        let add = if who.is_some() && !on { crate::tr!("account-again") } else { crate::tr!("account-add") };
        let rows = [(icon::PLUS, add, 2, true), (icon::REFRESH, crate::tr!("account-import"), 0, on), (icon::LOG_OUT, crate::tr!("account-sign-out"), 1, who.is_some())];
        for (glyph, label, what, _) in rows.into_iter().filter(|r| r.3) {
            if widgets::menu_action(ui, glyph, label) {
                did = Some(what);
            }
        }
    });
    if let Some(id) = to {
        app.switch_account(&id);
    }
    match did {
        Some(0) => app.import_subscriptions(),
        Some(2) => app.dialog = Some(Dialog::SignIn),
        Some(_) => app.sign_out(),
        None => {}
    }
}

/// An account to change to, in the menu: whether it was clicked.
fn other_row(ui: &mut Ui, who: &Who) -> bool {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::click());
    let resp = named(resp, &crate::tr!("account-switch-to", name = who.name.as_str())).on_hover_cursor(egui::CursorIcon::PointingHand);
    let over = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.12);
    ui.painter().rect_filled(r, theme::menu_row_radius(), theme::glass(0.08 * over));
    face(ui, pos2(r.left() + 23.0, r.center().y), 26.0, Some(who), theme::text_dim());
    let (x, w) = (r.left() + 46.0, r.width() - 56.0);
    widgets::text_at(ui, pos2(x, r.top() + 5.0), &who.name, theme::regular(13.5), theme::text(), w);
    widgets::text_at(ui, pos2(x, r.top() + 22.0), &who.handle, theme::regular(11.5), theme::text_dim(), w);
    resp.clicked()
}

/// Settings › General › Google account.
pub(super) fn settings(app: &mut App, ui: &mut Ui) {
    use super::pages::{divider, setting_row, settings_section, toggle};
    settings_section(ui, crate::tr!("account"), None, None, |ui| {
        let on = app.account.on();
        let title = app.account.who.as_ref().filter(|_| on).map_or(crate::tr!("account-none").to_owned(), |w| w.name.clone());
        setting_row(ui, &title, Some(crate::tr!("account-desc")), |ui| {
            if on {
                if widgets::pill(ui, crate::tr!("account-sign-out"), None, false).clicked() {
                    app.sign_out();
                }
                if widgets::pill(ui, crate::tr!("account-add"), None, false).clicked() && !app.account.busy() {
                    app.dialog = Some(Dialog::SignIn);
                }
            } else if widgets::pill(ui, if app.account.signing { crate::tr!("account-signing") } else { crate::tr!("account-sign-in") }, None, true).clicked() {
                app.sign_in();
            }
        });
        for o in app.account.others.clone() {
            divider(ui);
            setting_row(ui, &o.name, Some(&o.handle), |ui| {
                if widgets::pill(ui, crate::tr!("account-switch"), None, false).clicked() {
                    app.switch_account(o.id());
                }
            });
        }
        divider(ui);
        setting_row(ui, crate::tr!("account-tell"), Some(crate::tr!("account-tell-desc")), |ui| {
            toggle(ui, &mut app.account.tell, crate::tr!("account-tell"));
        });
    });
}

/// The page with the playlist `id`'s videos.
pub(super) fn list_page(id: &str) -> Page {
    if id == "WL" { Page::Shelf(Shelf::WatchLater) } else { Page::Online(id.to_owned()) }
}

/// One of YouTube's lists, as cards. `again`: it's to be asked for afresh. `remove`: what
/// taking one out of it is called.
pub(super) fn shelf(app: &mut App, ui: &mut Ui, page: &Page, again: bool, remove: Option<&str>) {
    if again || app.list_age(page).is_some_and(|age| age > OLD && app.page_scrolled < 10.0) {
        app.drop_list(page);
    }
    app.list(page);
    let Some((_, l)) = app.lists.last() else { return };
    if l.got.videos.is_empty() && app.account.expired {
        ui.add_space(40.0);
        ui.vertical_centered(|ui| ui.label(RichText::new(crate::tr!("account-expired")).font(theme::regular(14.0)).color(theme::text_dim())));
        return;
    }
    let pick = ui.push_id(page, |ui| videos::listed(ui, l, "shelf", true, remove, app.shorts.show)).inner;
    videos::foot(app, ui, page);
    if let Some(p) = pick {
        p.run(app);
    }
}

/// At the right of a title: between what's on YouTube and what's on this Mac. How much room it
/// takes.
pub(super) fn here_chip(app: &mut App, ui: &mut Ui, right: egui::Pos2) -> f32 {
    if !app.account.on() {
        return 0.0;
    }
    let label = if app.account.here { crate::tr!("on-youtube") } else { crate::tr!("on-this-mac") };
    if chip(ui, right, None, label, label, Chip::Plain).clicked() {
        app.account.here = !app.account.here;
    }
    chip_w(ui, None, label) + 8.0
}

pub(super) fn watch_later(app: &mut App, ui: &mut Ui) {
    let right = title_row(ui, crate::tr!("watch-later"));
    let page = Page::Shelf(Shelf::WatchLater);
    let again = again_button(ui, right, false);
    ui.add_space(18.0);
    if !app.account.on() {
        return nothing(ui, icon::CLOCK, crate::tr!("watch-later"), crate::tr!("needs-account"));
    }
    shelf(app, ui, &page, again, Some(crate::tr!("playlist-remove")));
}

/// The account's playlists, then those only on this Mac.
pub(super) fn playlists(app: &mut App, ui: &mut Ui, right: egui::Pos2) {
    if app.account.lists.is_none() || app.account.lists_old {
        app.ask_playlists();
    }
    let new = chip_w(ui, Some(icon::PLUS), crate::tr!("playlist-new")) + 8.0;
    if again_button(ui, right - vec2(new, 0.0), app.account.lists_asked) {
        app.ask_playlists();
    }
    match app.account.lists.clone() {
        None => {
            ui.add_space(40.0);
            ui.vertical_centered(widgets::loader);
        }
        Some(Err(why)) => {
            ui.label(RichText::new(why).font(theme::regular(14.0)).color(theme::text_dim()));
        }
        Some(Ok(all)) if all.is_empty() => {
            ui.label(RichText::new(crate::tr!("playlists-empty")).font(theme::regular(14.0)).color(theme::text_dim()));
        }
        Some(Ok(all)) => {
            let cards: Vec<Card> = all.iter().map(|p| Card { id: egui::Id::unique(&p.id), name: &p.name, count: p.count.clone(), picture: p.picture.clone() }).collect();
            if let Some(i) = playlist_cards(ui, &cards) {
                app.actions.push(Action::Go(list_page(&all[i].id)));
            }
        }
    }
}

/// One of them.
pub(super) fn online(app: &mut App, ui: &mut Ui, id: &str) {
    let page = Page::Online(id.to_owned());
    let (name, count) = app.account.list(id).map(|p| (p.name.clone(), p.count.clone())).unwrap_or_else(|| (crate::tr!("playlist").to_owned(), String::new()));
    let right = title_row(ui, &name);
    let again = again_button(ui, right, false);
    if !count.is_empty() {
        ui.label(RichText::new(count).font(theme::regular(14.0)).color(theme::text_dim()));
    }
    ui.add_space(14.0);
    app.list(&page);
    let videos = app.lists.last().map(|(_, l)| l.got.videos.clone()).unwrap_or_default();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
        if !videos.is_empty() && widgets::pill(ui, crate::tr!("play-all"), Some(icon::PLAY), true).clicked() {
            app.play_all(videos);
        }
        if widgets::pill(ui, crate::tr!("playlist-rename"), None, false).clicked() {
            app.dialog = Some(Dialog::NamePlaylist(Some(Which::There(id.to_owned())), name.clone()));
        }
        if widgets::pill(ui, crate::tr!("playlist-delete"), Some(icon::TRASH_2), false).clicked() {
            app.dialog = Some(Dialog::DeletePlaylist(Which::There(id.to_owned())));
        }
    });
    ui.add_space(22.0);
    shelf(app, ui, &page, again, Some(crate::tr!("playlist-remove")));
}

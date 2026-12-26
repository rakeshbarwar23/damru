//! What's yours, kept on this Mac: Home with the new videos of the channels you follow, those
//! channels, your history, the videos you liked, and your playlists.

use egui::{Color32, Rect, RichText, Sense, Ui, Vec2, pos2, vec2};

use super::dialogs::{Dialog, Which};
use super::pages::page_title;
use super::videos::{self, Pick};
use super::widgets::{self, named};
use super::{Action, App, Page};
use crate::account::{Edit, Shelf};
use crate::backend::Req;
use crate::browse::{Channel, Listing};
use crate::feed::Feed;
use crate::library;
use crate::model::Video;
use crate::theme::{self, icon};

/// Home asks the channels again once this old, seconds.
const FEED_EVERY: i64 = 20 * 60;
/// A long list is drawn this many at a time, more as it's scrolled.
const STEP: usize = 60;

/// The new videos of the channels followed.
#[derive(Default)]
pub(super) struct News {
    pub feed: Feed,
    /// All of them in order, as Home shows them.
    pub videos: Vec<Video>,
    /// All the channels are being asked, and when they last were.
    waits: bool,
    tried: i64,
    error: Option<String>,
}

impl News {
    pub fn load(dir: &std::path::Path, follows: &[library::Follow]) -> Self {
        let mut feed = Feed::load(dir);
        Self { videos: feed.merged(follows), feed, ..Default::default() }
    }
}

impl App {
    /// Follows `c`, or no longer.
    pub(super) fn toggle_follow(&mut self, c: &Channel) {
        if self.library.toggle_follow(c) && !self.news.feed.has(&c.id) {
            // Its page may be here already.
            let listed = self.lists.iter().find(|(_, l)| l.got.channel.as_ref().is_some_and(|o| o.id == c.id) && !l.got.videos.is_empty());
            match listed {
                Some((_, l)) => self.news.feed.take(&c.id, &l.got.videos, library::now()),
                None => self.backend.request(Req::Feed { ids: vec![c.id.clone()], all: false }),
            }
        }
        self.sort_news();
        self.tell_follow(c);
    }

    fn sort_news(&mut self) {
        self.news.videos = self.news.feed.merged(&self.library.follows);
        self.news.feed.save(self.backend.data_dir());
    }

    fn ask_news(&mut self) {
        if self.news.waits || self.library.follows.is_empty() {
            return;
        }
        self.news.waits = true;
        self.news.tried = library::now();
        self.news.error = None;
        self.backend.request(Req::Feed { ids: self.library.follows.iter().map(|f| f.id.clone()).collect(), all: true });
    }

    pub(super) fn on_feed(&mut self, all: bool, found: Vec<(String, Result<Listing, String>)>) {
        let (now, asked) = (library::now(), found.len());
        let mut errors = Vec::new();
        for (id, got) in found {
            match got {
                Ok(l) => {
                    if let Some(c) = &l.channel {
                        self.library.update(c);
                    }
                    self.news.feed.take(&id, &l.videos, now);
                }
                Err(e) => errors.push(e),
            }
        }
        if all {
            self.news.waits = false;
            // Some that failed keep the videos they had.
            if errors.len() < asked {
                self.news.feed.at = now;
            } else {
                self.news.error = errors.pop();
            }
        }
        self.sort_news();
    }

    /// Writes the library if it changed.
    pub(super) fn save_library(&mut self) {
        if let Err(e) = self.library.save(self.backend.data_dir()) {
            log::warn!("library: {e}");
            self.toast(crate::tr!("library-not-saved", error = e.to_string()));
        }
    }

    /// Takes the video `id` out of the page's own list.
    pub(super) fn remove_here(&mut self, id: &str) {
        match self.page.clone() {
            Page::History => {
                self.library.forget(id);
                super::next::forget_places(Some(id));
            }
            Page::Liked if self.account.shows() => {
                let v = Video { id: id.to_owned(), ..Default::default() };
                self.library.match_video(&v, Some(true), &Default::default(), None);
                self.toggle_like(&v);
                self.drop_video(&Page::Shelf(Shelf::Liked), id);
            }
            Page::Shelf(Shelf::WatchLater) => {
                self.edit_playlists(Edit::Put { id: "WL".into(), video: id.to_owned(), on: false });
                self.drop_video(&Page::Shelf(Shelf::WatchLater), id);
            }
            page @ Page::Online(_) => {
                let Page::Online(list) = &page else { return };
                self.edit_playlists(Edit::Put { id: list.clone(), video: id.to_owned(), on: false });
                self.drop_video(&page, id);
            }
            Page::Liked if self.library.likes(id) => self.toggle_like(&Video { id: id.to_owned(), ..Default::default() }),
            Page::Playlist(p) if self.library.playlist(p).is_some_and(|p| p.videos.iter().any(|v| v.id == id)) => self.library.toggle_in(p, &Video { id: id.to_owned(), ..Default::default() }),
            _ => {}
        }
    }

    pub(super) fn clear_history(&mut self) {
        self.library.clear_history();
        super::next::forget_places(None);
    }

    /// Plays all of `videos` in order, before what's in the queue already.
    pub(super) fn play_all(&mut self, mut videos: Vec<Video>) {
        if videos.is_empty() {
            return;
        }
        let first = videos.remove(0);
        self.queue.retain(|q| q.id != first.id && !videos.iter().any(|v| v.id == q.id));
        videos.append(&mut self.queue);
        self.queue = videos;
        self.play(first, None);
    }
}

/// How a [`chip`] stands out.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Chip {
    Plain,
    /// Turned on: in the accent colour.
    On,
    /// What's wanted most.
    Main,
}

const CHIP_H: f32 = 36.0;

pub(super) fn chip_w(ui: &Ui, glyph: Option<char>, label: &str) -> f32 {
    let text = if label.is_empty() { 0.0 } else { widgets::galley(ui, label, theme::semibold(13.5), Color32::PLACEHOLDER, f32::INFINITY).size().x };
    match (glyph, label.is_empty()) {
        (Some(_), true) => CHIP_H,
        (Some(_), false) => text + 24.0 + 30.0,
        (None, _) => text + 32.0,
    }
}

/// A rounded button whose right edge is at `right`. `name`: what it does, in full.
pub(super) fn chip(ui: &mut Ui, right: egui::Pos2, glyph: Option<char>, label: &str, name: &str, how: Chip) -> egui::Response {
    let w = chip_w(ui, glyph, label);
    let r = Rect::from_min_size(pos2(right.x - w, right.y - CHIP_H / 2.0), vec2(w, CHIP_H));
    let resp = named(ui.interact(r, ui.scope_id().with(("chip", name)), Sense::click()), name).on_hover_cursor(egui::CursorIcon::PointingHand);
    let resp = if label == name { resp } else { resp.on_hover_text(name) };
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
    let (fill, fg) = match how {
        Chip::Main if theme::light() => (theme::lerp_color(theme::text(), Color32::BLACK, h), Color32::WHITE),
        Chip::Main => (theme::lerp_color(Color32::from_gray(235), Color32::WHITE, h), Color32::from_gray(12)),
        Chip::Plain => (theme::glass(0.09 + 0.06 * h), theme::text()),
        Chip::On => (theme::glass(0.09 + 0.06 * h), ui.ctx().data(|d| d.get_temp::<Color32>(egui::Id::unique("accent"))).unwrap_or(theme::RED)),
    };
    ui.painter().rect_filled(r, CHIP_H / 2.0, fill);
    widgets::focus_ring(ui, &resp, r, CHIP_H / 2.0);
    let mut x = r.left() + 16.0;
    if let Some(g) = glyph {
        widgets::icon_at(ui, pos2(if label.is_empty() { r.center().x } else { x + 8.0 }, r.center().y), g, 17.0, fg);
        x += 24.0;
    }
    if !label.is_empty() {
        let g = widgets::galley(ui, label, theme::semibold(13.5), fg, f32::INFINITY);
        ui.painter().galley(pos2(x, r.center().y - g.size().y / 2.0), g, fg);
    }
    resp
}

/// Follow, or Following, for `c`. `small`: its icon alone. Gives how wide it is.
pub(super) fn follow_chip(app: &mut App, ui: &mut Ui, right: egui::Pos2, c: &Channel, small: bool) -> f32 {
    let on = app.library.follows(&c.id);
    let (glyph, label, name) = if on { (icon::CHECK, crate::tr!("follow-on"), crate::tr!("follow-stop")) } else { (icon::PLUS, crate::tr!("follow"), crate::tr!("follow")) };
    let label = if small { "" } else { label };
    if chip(ui, right, Some(glyph), label, name, if on { Chip::Plain } else { Chip::Main }).clicked() {
        app.toggle_follow(c);
    }
    chip_w(ui, Some(glyph), label)
}

/// A heading, and at its right `more` to click, if there's any: whether it was.
fn heading(ui: &mut Ui, title: &str, more: Option<&str>) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    let mut room = r.width();
    let mut clicked = false;
    if let Some(more) = more {
        let g = ui.painter().layout_no_wrap(more.to_owned(), theme::semibold(13.5), Color32::PLACEHOLDER);
        let at = Rect::from_min_size(pos2(r.right() - g.size().x, r.center().y - g.size().y / 2.0), g.size());
        let resp = named(ui.interact(at.expand(6.0), ui.scope_id().with(("more", title)), Sense::click()), more).on_hover_cursor(egui::CursorIcon::PointingHand);
        ui.painter().galley(at.min, g, if resp.hovered() { theme::text() } else { theme::text_dim() });
        room -= at.width() + 20.0;
        clicked = resp.clicked();
    }
    widgets::text_at(ui, r.min, title, theme::bold(20.0), theme::text(), room);
    ui.add_space(12.0);
    clicked
}

/// Nothing in a list yet, and how something gets there.
pub(super) fn nothing(ui: &mut Ui, glyph: char, title: &str, how: &str) {
    ui.add_space(72.0);
    ui.vertical_centered(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
        widgets::icon_at(ui, r.center(), glyph, 40.0, theme::text_faint());
        ui.add_space(14.0);
        ui.label(RichText::new(title).font(theme::semibold(18.0)).color(theme::text()));
        ui.add_space(6.0);
        ui.label(RichText::new(how).font(theme::regular(14.0)).color(theme::text_dim()));
    });
}

/// How many of `total` to draw now, under `key`.
fn shown(ui: &Ui, key: &str, total: usize) -> usize {
    ui.data(|d| d.get_temp(egui::Id::unique(("shown", key)))).unwrap_or(STEP).min(total)
}

/// Draws more of them next time once the end of these is near.
fn show_more(ui: &Ui, key: &str, drawn: usize, total: usize) {
    if drawn < total && ui.cursor().top() < ui.clip_rect().bottom() + 900.0 {
        ui.data_mut(|d| d.insert_temp(egui::Id::unique(("shown", key)), drawn + STEP));
        ui.ctx().request_repaint();
    }
}

/// The page's title with room for buttons at its right: their right end.
pub(super) fn title_row(ui: &mut Ui, title: &str) -> egui::Pos2 {
    let top = ui.cursor().top();
    page_title(ui, title);
    pos2(ui.max_rect().right(), (top + 14.0 + ui.cursor().top()) / 2.0)
}

fn count(n: usize) -> String {
    crate::tr!("videos-count", count = n)
}

/// The round arrow whose right end is at `right`: whether it was clicked. `waits`: what it asks
/// for is on its way.
pub(super) fn again_button(ui: &mut Ui, right: egui::Pos2, waits: bool) -> bool {
    let r = Rect::from_center_size(right - vec2(CHIP_H / 2.0, 0.0), Vec2::splat(CHIP_H));
    let resp = named(ui.interact(r, ui.scope_id().with("news-again"), Sense::click()), crate::tr!("news-again")).on_hover_text(crate::tr!("news-again")).on_hover_cursor(egui::CursorIcon::PointingHand);
    if waits {
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(egui::Layout::centered_and_justified(egui::Direction::TopDown)));
        child.add(egui::Spinner::new().size(18.0).color(theme::text_dim()));
        return false;
    }
    widgets::icon_at(ui, r.center(), icon::REFRESH, 18.0, if resp.hovered() { theme::text() } else { theme::text_dim() });
    resp.clicked()
}

pub(super) fn home(app: &mut App, ui: &mut Ui) {
    let right = title_row(ui, crate::tr!("settings-home"));
    if app.account.on() {
        let again = again_button(ui, right, false);
        ui.add_space(18.0);
        return super::account::shelf(app, ui, &Page::Shelf(Shelf::ForYou), again, None);
    }
    let follows = !app.library.follows.is_empty();
    if follows {
        if library::now() - app.news.feed.at.max(app.news.tried) > FEED_EVERY {
            app.ask_news();
        }
        if again_button(ui, right, app.news.waits) {
            app.ask_news();
        }
    }
    ui.add_space(18.0);
    if !follows && app.library.history.is_empty() {
        ui.add_space(72.0);
        ui.vertical_centered(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(56.0), Sense::hover());
            super::pages::icon_at(ui, crate::appicon::get(app.app_icon), r);
            ui.add_space(16.0);
            ui.label(RichText::new(crate::tr!("home-empty-title")).font(theme::semibold(18.0)).color(theme::text()));
            ui.add_space(6.0);
            ui.label(RichText::new(crate::tr!("home-empty-desc")).font(theme::regular(14.0)).color(theme::text_dim()));
        });
        return;
    }
    let mut pick = None;
    if !app.library.history.is_empty() {
        if heading(ui, crate::tr!("home-recent"), Some(crate::tr!("home-all"))) {
            app.actions.push(Action::Go(Page::History));
        }
        // One row of them, or two with nothing under it.
        let n = videos::columns(ui.available_width()) * if follows { 1 } else { 2 };
        pick = videos::grid(ui, app.library.history.iter().take(n).map(|s| &s.video), "home-recent", true, None);
        ui.add_space(30.0);
    }
    if !follows {
        ui.label(RichText::new(crate::tr!("home-follow")).font(theme::regular(14.0)).color(theme::text_dim()));
    } else {
        heading(ui, crate::tr!("home-news"), None);
        if let Some(why) = app.news.error.clone() {
            ui.label(RichText::new(why).font(theme::regular(14.0)).color(theme::text_dim()));
            ui.add_space(12.0);
            if widgets::pill(ui, crate::tr!("ui-try-again"), None, false).clicked() {
                app.ask_news();
            }
            ui.add_space(18.0);
        }
        if app.news.videos.is_empty() {
            if app.news.waits {
                ui.add_space(30.0);
                ui.vertical_centered(widgets::loader);
            } else if app.news.error.is_none() {
                ui.label(RichText::new(crate::tr!("home-no-news")).font(theme::regular(14.0)).color(theme::text_dim()));
            }
        } else {
            let (all, n) = (app.news.videos.len(), shown(ui, "news", app.news.videos.len()));
            pick = videos::grid(ui, &app.news.videos[..n], "home-news", true, None).or(pick);
            show_more(ui, "news", n, all);
        }
    }
    if let Some(p) = pick {
        p.run(app);
    }
}

pub(super) fn following(app: &mut App, ui: &mut Ui) {
    let right = title_row(ui, crate::tr!("following"));
    if app.account.on() {
        let label = if app.account.channels { crate::tr!("sub-videos") } else { crate::tr!("sub-channels") };
        let again = again_button(ui, right - vec2(chip_w(ui, None, label) + 8.0, 0.0), false);
        if chip(ui, right, None, label, label, Chip::Plain).clicked() {
            app.account.channels = !app.account.channels;
        }
        ui.add_space(18.0);
        if !app.account.channels {
            return super::account::shelf(app, ui, &Page::Shelf(Shelf::Subscriptions), again, None);
        }
        if again {
            app.import_subscriptions();
        }
    } else {
        ui.add_space(18.0);
    }
    if app.library.follows.is_empty() {
        return nothing(ui, icon::USERS, crate::tr!("following-empty"), crate::tr!("following-empty-desc"));
    }
    let all: Vec<Channel> = app.library.follows.iter().map(library::Follow::channel).collect();
    for c in &all {
        if ui.push_id(&c.id, |ui| videos::channel_row(app, ui, c)).inner {
            app.actions.push(Action::Go(Page::Channel(c.id.clone())));
        }
        ui.add_space(8.0);
    }
}

pub(super) fn history(app: &mut App, ui: &mut Ui) {
    let mut right = title_row(ui, crate::tr!("history"));
    right.x -= super::account::here_chip(app, ui, right);
    if app.account.shows() {
        let again = again_button(ui, right, false);
        ui.add_space(18.0);
        return super::account::shelf(app, ui, &Page::Shelf(Shelf::History), again, None);
    }
    if app.library.history.is_empty() {
        return nothing(ui, icon::HISTORY, crate::tr!("history-empty"), crate::tr!("history-empty-desc"));
    }
    if chip(ui, right, Some(icon::TRASH_2), crate::tr!("history-clear"), crate::tr!("history-clear"), Chip::Plain).clicked() {
        app.dialog = Some(Dialog::ClearHistory);
    }
    ui.add_space(18.0);
    let (now, all) = (library::now(), app.library.history.len());
    let n = shown(ui, "history", all);
    let when = |at: i64| match library::days_ago(at, now) {
        ..=0 => 0,
        1 => 1,
        2..=6 => 2,
        _ => 3,
    };
    let names = [crate::tr!("history-today"), crate::tr!("history-yesterday"), crate::tr!("history-week"), crate::tr!("history-earlier")];
    let mut pick = None;
    for some in app.library.history[..n].chunk_by(|a, b| when(a.at) == when(b.at)) {
        let name = names[when(some[0].at)];
        heading(ui, name, None);
        pick = videos::grid(ui, some.iter().map(|s| &s.video), name, true, Some(crate::tr!("history-remove"))).or(pick);
        ui.add_space(30.0);
    }
    show_more(ui, "history", n, all);
    if let Some(p) = pick {
        p.run(app);
    }
}

pub(super) fn liked(app: &mut App, ui: &mut Ui) {
    let mut right = title_row(ui, crate::tr!("liked"));
    right.x -= super::account::here_chip(app, ui, right);
    if app.account.shows() {
        let again = again_button(ui, right, false);
        ui.add_space(18.0);
        return super::account::shelf(app, ui, &Page::Shelf(Shelf::Liked), again, Some(crate::tr!("liked-remove")));
    }
    let all = app.library.likes.len();
    if all == 0 {
        return nothing(ui, icon::THUMBS_UP, crate::tr!("liked-empty"), crate::tr!("liked-empty-desc"));
    }
    if chip(ui, right, Some(icon::PLAY), crate::tr!("play-all"), crate::tr!("play-all"), Chip::Main).clicked() {
        app.play_all(app.library.likes.clone());
    }
    ui.label(RichText::new(count(all)).font(theme::regular(14.0)).color(theme::text_dim()));
    ui.add_space(18.0);
    let n = shown(ui, "liked", all);
    let pick = videos::grid(ui, &app.library.likes[..n], "liked", true, Some(crate::tr!("liked-remove")));
    show_more(ui, "liked", n, all);
    if let Some(p) = pick {
        p.run(app);
    }
}

pub(super) fn playlists(app: &mut App, ui: &mut Ui) {
    let right = title_row(ui, crate::tr!("playlists"));
    if chip(ui, right, Some(icon::PLUS), crate::tr!("playlist-new"), crate::tr!("playlist-new"), Chip::Main).clicked() {
        app.dialog = Some(Dialog::NamePlaylist(None, String::new()));
    }
    ui.add_space(18.0);
    if app.account.on() {
        super::account::playlists(app, ui, right);
        if app.library.playlists.is_empty() {
            return;
        }
        ui.add_space(34.0);
        heading(ui, crate::tr!("on-this-mac"), None);
    } else if app.library.playlists.is_empty() {
        return nothing(ui, icon::LIST_VIDEO, crate::tr!("playlists-empty"), crate::tr!("playlists-empty-desc"));
    }
    let cards: Vec<Card> = app.library.playlists.iter().map(|p| Card { id: egui::Id::unique(("here", p.id)), name: &p.name, count: count(p.videos.len()), picture: p.videos.first().and_then(|v| v.thumbs.first()).map(|t| t.url.clone()) }).collect();
    if let Some(i) = playlist_cards(ui, &cards) {
        app.actions.push(Action::Go(Page::Playlist(app.library.playlists[i].id)));
    }
}

/// A playlist as Playlists shows it.
pub(super) struct Card<'a> {
    pub id: egui::Id,
    pub name: &'a str,
    pub count: String,
    pub picture: Option<String>,
}

/// As many beside each other as fit: which was clicked.
pub(super) fn playlist_cards(ui: &mut Ui, all: &[Card]) -> Option<usize> {
    let columns = videos::columns(ui.available_width());
    let w = videos::column_w(ui.available_width(), columns);
    let mut open = None;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = vec2(videos::GAP, 18.0);
        for (row, some) in all.chunks(columns).enumerate() {
            ui.horizontal(|ui| {
                for (i, c) in some.iter().enumerate() {
                    if ui.push_id(c.id, |ui| playlist_card(ui, c, w)).inner {
                        open = Some(row * columns + i);
                    }
                }
            });
        }
    });
    open
}

fn playlist_card(ui: &mut Ui, p: &Card, w: f32) -> bool {
    let h = w * 9.0 / 16.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h + 54.0), Sense::click());
    let resp = named(resp, p.name).on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let (thumb, radius) = (Rect::from_min_size(rect.min, vec2(w, h)), theme::thumb_radius() * 1.5);
    let lit = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
    ui.painter().rect_filled(thumb, radius, theme::glass(0.07));
    match &p.picture {
        Some(url) => {
            widgets::paint_cover(ui, url, thumb, radius);
            ui.painter().rect_filled(thumb, radius, theme::shade(0.3 * lit));
        }
        None => widgets::icon_at(ui, thumb.center(), icon::LIST_VIDEO, 34.0, theme::text_faint()),
    }
    widgets::focus_ring(ui, &resp, thumb, radius);
    widgets::text_at(ui, pos2(rect.left(), thumb.bottom() + 10.0), p.name, theme::semibold(14.5), theme::text(), w);
    widgets::text_at(ui, pos2(rect.left(), thumb.bottom() + 31.0), &p.count, theme::regular(13.0), theme::text_dim(), w);
    resp.clicked()
}

pub(super) fn playlist(app: &mut App, ui: &mut Ui, id: u64) {
    let Some(p) = app.library.playlist(id) else {
        // Deleted, and come back to.
        return nothing(ui, icon::LIST_VIDEO, crate::tr!("playlist-gone"), "");
    };
    page_title(ui, &p.name);
    let (name, all) = (p.name.clone(), p.videos.len());
    ui.label(RichText::new(count(all)).font(theme::regular(14.0)).color(theme::text_dim()));
    ui.add_space(14.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
        if all > 0 && widgets::pill(ui, crate::tr!("play-all"), Some(icon::PLAY), true).clicked() {
            app.play_all(app.library.playlist(id).map(|p| p.videos.clone()).unwrap_or_default());
        }
        if all > 0 && app.account.on() && widgets::pill(ui, crate::tr!("playlist-send"), None, false).clicked() {
            let videos = app.library.playlist(id).map(|p| p.videos.iter().map(|v| v.id.clone()).collect()).unwrap_or_default();
            app.edit_playlists(Edit::New { name: name.clone(), videos });
        }
        if widgets::pill(ui, crate::tr!("playlist-rename"), None, false).clicked() {
            app.dialog = Some(Dialog::NamePlaylist(Some(Which::Here(id)), name.clone()));
        }
        if widgets::pill(ui, crate::tr!("playlist-delete"), Some(icon::TRASH_2), false).clicked() {
            app.dialog = Some(Dialog::DeletePlaylist(Which::Here(id)));
        }
    });
    ui.add_space(22.0);
    if all == 0 {
        return nothing(ui, icon::LIST_VIDEO, crate::tr!("playlist-empty"), crate::tr!("playlists-empty-desc"));
    }
    let n = shown(ui, "playlist", all);
    let (mut pick, mut gone) = (None, None);
    if let Some(p) = app.library.playlist(id) {
        for v in &p.videos[..n] {
            let (it, x) = ui.push_id(&v.id, |ui| videos::row_with(ui, v, icon::X, crate::tr!("playlist-remove"))).inner;
            pick = it.or(pick);
            if x {
                gone = Some(v.id.clone());
            }
            ui.add_space(12.0);
        }
    }
    show_more(ui, "playlist", n, all);
    if let Some(p) = gone.map(Pick::Remove).or(pick) {
        p.run(app);
    }
}

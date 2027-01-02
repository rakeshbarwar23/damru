//! Lists of videos: search results, a channel's page, and the cards both they and Home show.

use egui::{Color32, Rect, RichText, Sense, Ui, Vec2, pos2, vec2};

use super::pages::page_title;
use super::widgets::{self, named};
use super::{Action, App, Page, arrive};
use crate::backend::Req;
use crate::browse::{Channel, Listing, Sift};
use crate::model::Video;
use crate::theme::{self, icon};

/// How many lists are kept for going back to.
const KEPT: usize = 30;
pub(super) const GAP: f32 = 18.0;
/// Under a card's picture: two lines of title, the channel, and views and age.
const CARD_TEXT: f32 = 92.0;
/// This far above a list's end, the next of it is asked for.
const AHEAD: f32 = 900.0;
/// Shorts come eight at a time, and slowly.
const AHEAD_SHORTS: f32 = 2000.0;

/// A search's or a channel's videos, as far as they've been asked for.
#[derive(Default)]
pub(super) struct List {
    pub got: Listing,
    pub error: Option<String>,
    /// The request it waits for.
    ask: Option<u64>,
    /// When it was first asked for, on the app's clock.
    since: f64,
    /// Which of its orders it's in.
    pub sort: usize,
}

impl List {
    /// More of it is on its way.
    pub(super) fn waits(&self) -> bool {
        self.ask.is_some()
    }
}

impl App {
    /// `page`'s list: asked for if it isn't there, and made the latest used.
    pub(super) fn list(&mut self, page: &Page) -> &List {
        let i = match self.lists.iter().position(|(p, _)| p == page) {
            Some(i) => i,
            None => {
                self.lists.push((page.clone(), List { since: super::clock(), ..Default::default() }));
                if self.lists.len() > KEPT {
                    self.lists.remove(0);
                }
                self.ask_list(page);
                self.lists.len() - 1
            }
        };
        let kept = self.lists.remove(i);
        self.lists.push(kept);
        &self.lists.last().expect("just added").1
    }

    pub(super) fn list_age(&self, page: &Page) -> Option<f64> {
        self.lists.iter().find(|(p, _)| p == page).map(|(_, l)| super::clock() - l.since)
    }

    /// Forgets `page`'s list, to be asked for afresh, unless it's on its way.
    pub(super) fn drop_list(&mut self, page: &Page) {
        self.lists.retain(|(p, l)| p != page || l.ask.is_some());
    }

    /// Takes the video `id` out of `page`'s list, as YouTube is told to.
    pub(super) fn drop_video(&mut self, page: &Page, id: &str) {
        if let Some((_, l)) = self.lists.iter_mut().find(|(p, _)| p == page) {
            l.got.videos.retain(|v| v.id != id);
        }
    }

    /// Asks for the first of `page`'s list, or for the next of it.
    pub(super) fn ask_list(&mut self, page: &Page) {
        self.list_asks += 1;
        let ask = self.list_asks;
        let Some((_, l)) = self.lists.iter_mut().find(|(p, _)| p == page) else { return };
        if l.ask.is_some() {
            return;
        }
        l.ask = Some(ask);
        l.error = None;
        self.backend.request(Req::List { page: page.clone(), more: l.got.more.clone(), whose: l.got.channel.clone(), ask });
    }

    /// Has `page`'s list come in the order `which` of those it can be in.
    pub(super) fn resort(&mut self, page: &Page, which: usize) {
        let Some((_, l)) = self.lists.iter_mut().find(|(p, _)| p == page) else { return };
        let Some((_, token)) = l.got.sorts.get(which).cloned() else { return };
        // An answer still to come is for the order before.
        l.ask = None;
        l.sort = which;
        (l.got.videos, l.got.shorts) = Default::default();
        l.got.more = Some(token);
        self.ask_list(page);
    }

    pub(super) fn on_list(&mut self, page: &Page, ask: u64, found: Result<Listing, String>) {
        // One let go meanwhile, or asked for again.
        let Some((_, l)) = self.lists.iter_mut().find(|(p, l)| p == page && l.ask == Some(ask)) else { return };
        l.ask = None;
        match found {
            Ok(next) => l.got.add(next),
            Err(e) => l.error = Some(e),
        }
    }
}

impl Listing {
    /// `next` after what's here: none twice.
    fn add(&mut self, next: Listing) {
        let count = |l: &Self| l.videos.len() + l.shorts.len() + l.channels.len() + l.playlists.len();
        let had = count(self);
        for v in next.shorts {
            if !self.shorts.iter().any(|o| o.id == v.id) {
                self.shorts.push(v);
            }
        }
        for v in next.videos {
            if !self.videos.iter().any(|o| o.same(&v)) {
                self.videos.push(v);
            }
        }
        for c in next.channels {
            if !self.channels.iter().any(|o| o.id == c.id) {
                self.channels.push(c);
            }
        }
        for p in next.playlists {
            if !self.playlists.iter().any(|o| o.id == p.id) {
                self.playlists.push(p);
            }
        }
        // The next part of a list has none of these.
        if self.sorts.is_empty() {
            self.sorts = next.sorts;
        }
        self.instead = self.instead.take().or(next.instead);
        if !next.topics.is_empty() {
            self.topics = next.topics;
        }
        self.shelves.extend(next.shelves);
        self.charts.extend(next.charts);
        self.channel = self.channel.take().or(next.channel);
        // A part with nothing new, but a next one: it could go on so for ever.
        self.more = next.more.filter(|m| count(self) > had && self.more.as_ref() != Some(m));
    }
}

/// What was asked of a card.
pub(super) enum Pick {
    Play(Video),
    Channel(String),
    /// After this one: at once, or once the queue's been through.
    Queue(Video, bool),
    /// Into a playlist, which is asked.
    Save(Video),
    /// As a file.
    Download(Video),
    /// Out of the list the page shows.
    Remove(String),
}

impl Pick {
    pub(super) fn run(self, app: &mut App) {
        match self {
            Self::Play(v) => app.play(v, None),
            // A mix is no one video: it plays.
            Self::Queue(v, _) if v.mix.is_some() => app.play(v, None),
            Self::Queue(v, first) => app.add_to_queue(v, first),
            Self::Save(v) => app.dialog = Some(super::dialogs::Dialog::Save(v, String::new())),
            Self::Download(v) => app.ask_download(v),
            Self::Remove(id) => app.remove_here(&id),
            Self::Channel(id) => app.actions.push(Action::Go(Page::Channel(id))),
        }
    }
}

pub(super) fn search(app: &mut App, ui: &mut Ui, query: &str, sift: Sift) {
    let page = Page::Search(query.to_owned(), sift);
    page_title(ui, query);
    ui.add_space(14.0);
    if let Some(to) = sifts(ui, sift, app.shorts.show) {
        app.actions.push(Action::Go(Page::Search(query.to_owned(), to)));
    }
    ui.add_space(18.0);
    app.list(&page);
    let Some((_, l)) = app.lists.last() else { return };
    if let Some(q) = &l.got.instead {
        ui.label(RichText::new(crate::tr!("search-instead", words = q.as_str())).font(theme::regular(14.0)).color(theme::text_dim()));
        ui.add_space(14.0);
    }
    let mut pick = None;
    // The channels asked for are all of them.
    let some: Vec<Channel> = l.got.channels.iter().take(if sift.kind == 2 { usize::MAX } else { 3 }).cloned().collect();
    for c in &some {
        if ui.push_id(&c.id, |ui| channel_row(app, ui, c)).inner {
            pick = Some(Pick::Channel(c.id.clone()));
        }
        ui.add_space(10.0);
    }
    let Some((_, l)) = app.lists.last() else { return };
    let open = if sift.kind == 3 {
        playlists(ui, &l.got.playlists)
    } else {
        // Shorts that were asked for are more than a row.
        pick = if sift.kind == 9 { super::shorts::grid(ui, &l.got.shorts, "search-all-shorts") } else { listed(ui, l, "search", true, None, app.shorts.show) }.or(pick);
        // One row of them, once the videos have been gone through.
        let some = &l.got.playlists[..l.got.playlists.len().min(columns(ui.available_width()))];
        if sift.kind == 0 && !some.is_empty() && !l.got.videos.is_empty() {
            ui.add_space(26.0);
            super::yours::heading(ui, crate::tr!("playlists"), None);
            playlists(ui, some)
        } else {
            None
        }
    };
    foot(app, ui, &page);
    if let Some(p) = open {
        app.actions.push(Action::Go(p));
    } else if let Some(p) = pick {
        p.run(app);
    }
}

/// What a search can be narrowed to: what it's to be now, if that changed.
fn sifts(ui: &mut Ui, now: Sift, shorts: bool) -> Option<Sift> {
    let mut to = now;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 8.0);
        for (kind, name) in [(0, crate::tr!("topics-all")), (1, crate::tr!("channel-videos")), (9, crate::tr!("shorts")), (2, crate::tr!("sub-channels")), (3, crate::tr!("playlists")), (Sift::LIVE, crate::tr!("video-live"))] {
            if (kind != 9 || shorts) && widgets::pill(ui, name, None, now.kind == kind).clicked() {
                // A channel or a playlist has no length.
                to = if matches!(kind, 2 | 3) { Sift { kind, ..Default::default() } } else { Sift { kind, ..now } };
            }
        }
        if matches!(now.kind, 2 | 3) {
            return;
        }
        let when = [(0, crate::tr!("sift-any-time")), (2, crate::tr!("sift-today")), (3, crate::tr!("sift-week")), (4, crate::tr!("sift-month")), (5, crate::tr!("sift-year"))];
        one_of(ui, crate::tr!("sift-when"), &when, &mut to.when);
        let long = [(0, crate::tr!("sift-any-length")), (4, crate::tr!("sift-short")), (5, crate::tr!("sift-medium")), (2, crate::tr!("sift-long"))];
        one_of(ui, crate::tr!("sift-length"), &long, &mut to.long);
        let mut popular = u8::from(to.popular);
        one_of(ui, crate::tr!("sift-order"), &[(0, crate::tr!("sift-relevant")), (1, crate::tr!("sift-popular"))], &mut popular);
        to.popular = popular == 1;
    });
    (to != now).then_some(to)
}

fn one_of(ui: &mut Ui, name: &str, all: &[(u8, &str)], now: &mut u8) {
    let said = all.iter().find(|(v, _)| v == now).map_or(name, |(_, n)| n);
    let button = super::pages::dropdown_button(ui, said, 128.0, name);
    widgets::menu_popup(&button).show(|ui| {
        widgets::menu_body(ui, 190.0);
        for (v, n) in all {
            if super::pages::option_row(ui, n, v == now).clicked() {
                *now = *v;
                ui.close();
            }
        }
    });
}

/// Playlists as cards: the page of the one that was clicked.
pub(super) fn playlists(ui: &mut Ui, all: &[crate::account::Playlist]) -> Option<Page> {
    let cards: Vec<_> = all.iter().map(|p| super::yours::Card { id: egui::Id::unique(("list", &p.id)), name: &p.name, count: p.count.clone(), picture: p.picture.clone() }).collect();
    super::yours::playlist_cards(ui, &cards).map(|i| Page::Public { id: all[i].id.clone(), name: all[i].name.clone() })
}

/// What's at a list's end: more on its way, or why there isn't any. Asks for the next as it
/// nears.
pub(super) fn foot(app: &mut App, ui: &mut Ui, page: &Page) {
    let Some((_, l)) = app.lists.last() else { return };
    let empty = l.got.videos.is_empty() && l.got.shorts.is_empty() && l.got.channels.is_empty() && l.got.playlists.is_empty() && l.got.shelves.is_empty() && l.got.charts.is_empty();
    ui.add_space(if empty { 72.0 } else { 20.0 });
    if let Some(why) = l.error.clone() {
        ui.vertical_centered(|ui| {
            ui.label(RichText::new(why).font(theme::regular(14.0)).color(theme::text_dim()));
            ui.add_space(12.0);
            if widgets::pill(ui, crate::tr!("ui-try-again"), None, false).clicked() {
                app.ask_list(page);
            }
        });
    } else if l.ask.is_some() {
        ui.vertical_centered(widgets::loader);
    } else if empty {
        ui.vertical_centered(|ui| ui.label(RichText::new(crate::tr!("nav-no-results")).font(theme::semibold(18.0)).color(theme::text_dim())));
    } else if l.got.more.is_some() && ui.cursor().top() < ui.clip_rect().bottom() + if *page == Page::Shorts { AHEAD_SHORTS } else { AHEAD } {
        app.ask_list(page);
    }
}

/// `l`'s videos, and after the first rows of them its Shorts, if they're to be shown.
pub(super) fn listed(ui: &mut Ui, l: &List, key: &str, channels: bool, remove: Option<&str>, shorts: bool) -> Option<Pick> {
    if !shorts || l.got.shorts.is_empty() {
        return grid(ui, &l.got.videos, key, channels, remove);
    }
    let (first, rest) = l.got.videos.split_at(l.got.videos.len().min(2 * columns(ui.available_width())));
    let mut pick = grid(ui, first, key, channels, remove);
    ui.add_space(26.0);
    pick = super::shorts::row(ui, &l.got.shorts, key).or(pick);
    ui.add_space(26.0);
    ui.push_id("rest", |ui| grid(ui, rest, &format!("{key}-rest"), channels, remove)).inner.or(pick)
}

/// How many cards go beside each other in `room`, and how wide each is.
pub(super) fn columns(room: f32) -> usize {
    ((room + GAP) / (260.0 + GAP)).floor().max(1.0) as usize
}

pub(super) fn column_w(room: f32, columns: usize) -> f32 {
    (room - GAP * (columns as f32 - 1.0)) / columns as f32
}

/// `videos` as cards, as many beside each other as fit.
/// `remove`: what taking one out of the list is called, where it can be.
pub(super) fn grid<'a>(ui: &mut Ui, videos: impl IntoIterator<Item = &'a Video>, key: &str, channels: bool, remove: Option<&str>) -> Option<Pick> {
    let videos: Vec<&Video> = videos.into_iter().collect();
    let columns = columns(ui.available_width());
    let w = column_w(ui.available_width(), columns);
    let mut pick = None;
    ui.push_id(key, |ui| {
        ui.spacing_mut().item_spacing = vec2(GAP, 18.0);
        // The cards come in one after another as the page opens.
        let shown = arrive::group(ui, key);
        for (row, some) in videos.chunks(columns).enumerate() {
            ui.horizontal(|ui| {
                for (i, v) in some.iter().enumerate() {
                    let p = arrive::item(ui, shown, row * columns + i, 16.0, |ui| ui.push_id((&v.id, &v.mix), |ui| card(ui, v, w, channels, remove)).inner);
                    pick = p.or(pick.take());
                }
            });
        }
    });
    pick
}

/// A click plays it; the middle button, or ⌘, puts it in the queue, as a browser opens a tab
/// behind the one you're on.
pub(super) fn clicked(ui: &Ui, resp: &egui::Response, v: &Video) -> Option<Pick> {
    if resp.hovered() {
        // Pointed at a moment, it's got ready to play (`App::get_ready`).
        ui.data_mut(|d| d.insert_temp(egui::Id::unique("pointed-at"), v.id.clone()));
    }
    let behind = resp.middle_clicked() || resp.clicked() && ui.input(|i| i.modifiers.command);
    if behind { Some(Pick::Queue(v.clone(), false)) } else { resp.clicked().then(|| Pick::Play(v.clone())) }
}

/// A right click on a video: what can be done with it.
pub(super) fn menu(resp: &egui::Response, v: &Video, remove: Option<&str>, pick: &mut Option<Pick>) {
    widgets::right_click_menu(resp).show(|ui| {
        widgets::menu_body(ui, 190.0);
        if v.mix.is_some() {
            if widgets::menu_action(ui, icon::PLAY, crate::tr!("mix-play")) {
                *pick = Some(Pick::Play(v.clone()));
            }
            return;
        }
        if !v.live && widgets::menu_action(ui, icon::MIX, crate::tr!("mix-start")) {
            *pick = Some(Pick::Play(v.as_mix()));
        }
        if widgets::menu_action(ui, icon::SKIP_FORWARD, crate::tr!("queue-next")) {
            *pick = Some(Pick::Queue(v.clone(), true));
        }
        if widgets::menu_action(ui, icon::LIST_MUSIC, crate::tr!("queue-add")) {
            *pick = Some(Pick::Queue(v.clone(), false));
        }
        if widgets::menu_action(ui, icon::LIST_PLUS, crate::tr!("save-to")) {
            *pick = Some(Pick::Save(v.clone()));
        }
        if !v.live && widgets::menu_action(ui, icon::DOWNLOAD, crate::tr!("download")) {
            *pick = Some(Pick::Download(v.clone()));
        }
        if let Some(id) = &v.channel_id
            && widgets::menu_action(ui, icon::CHEVRON_RIGHT, crate::tr!("video-channel"))
        {
            *pick = Some(Pick::Channel(id.clone()));
        }
        if widgets::menu_action(ui, icon::LINK, crate::tr!("ui-copy-link")) {
            ui.ctx().copy_text(crate::link::watch_url(&v.id));
        }
        if let Some(what) = remove
            && widgets::menu_action(ui, icon::X, what)
        {
            *pick = Some(Pick::Remove(v.id.clone()));
        }
    });
}

/// A small button on a thumbnail's corner, there while the pointer's over it: whether it was
/// clicked.
/// `nth`: from the corner.
fn corner_button(ui: &Ui, over: &egui::Response, thumb: Rect, nth: u8, glyph: char, tip: &str) -> bool {
    let r = Rect::from_min_size(pos2(thumb.right() - 36.0 * f32::from(nth + 1), thumb.top() + 6.0), Vec2::splat(30.0));
    if !over.contains_pointer() {
        return false;
    }
    let resp = named(ui.interact(r, over.id.with(("corner", nth)), Sense::click()), tip).on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand);
    ui.painter().rect_filled(r, 8.0, theme::shade(if resp.hovered() { 0.95 } else { 0.75 }));
    widgets::icon_at(ui, r.center(), glyph, 16.0, Color32::WHITE);
    resp.clicked()
}

/// A video waiting in the queue: what was asked of it, and whether it's to go.
pub(super) fn queued(ui: &mut Ui, v: &Video) -> (Option<Pick>, bool) {
    let (pick, gone) = row_with(ui, v, icon::X, crate::tr!("queue-remove"));
    (pick, gone)
}

/// A video as a card `w` wide: its thumbnail with its length on it, title, channel, and views.
fn card(ui: &mut Ui, v: &Video, w: f32, channels: bool, remove: Option<&str>) -> Option<Pick> {
    let thumb_h = w * 9.0 / 16.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, thumb_h + CARD_TEXT - if channels { 0.0 } else { 19.0 }), Sense::click());
    let resp = named(resp, &v.title).on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return None;
    }
    let thumb = Rect::from_min_size(rect.min, vec2(w, thumb_h));
    picture(ui, &resp, v, thumb, theme::thumb_radius() * 1.5);
    let mut pick = clicked(ui, &resp, v);
    menu(&resp, v, remove, &mut pick);
    if v.mix.is_none() && corner_button(ui, &resp, thumb, 0, icon::LIST_MUSIC, crate::tr!("queue-add")) {
        pick = Some(Pick::Queue(v.clone(), false));
    }
    if remove.is_some_and(|what| corner_button(ui, &resp, thumb, 1, icon::X, what)) {
        pick = Some(Pick::Remove(v.id.clone()));
    }
    let g = widgets::galley_wrapped_based(ui, &v.title, theme::semibold(14.5), theme::text(), w, 2, None);
    let mut y = thumb.bottom() + 10.0;
    let title_h = g.size().y;
    ui.painter().galley(pos2(rect.left(), y), g, theme::text());
    y += title_h + 4.0;
    if channels {
        if channel_name(ui, pos2(rect.left(), y), &v.channel, v.channel_id.as_deref(), 13.0, w) {
            pick = v.channel_id.clone().map(Pick::Channel);
        }
        y += 19.0;
    }
    widgets::text_at(ui, pos2(rect.left(), y), &v.info, theme::regular(13.0), theme::text_dim(), w);
    pick
}

/// A video as a row `w` wide, for beside another: its thumbnail, then the rest.
pub(super) fn row(ui: &mut Ui, v: &Video) -> Option<Pick> {
    let (pick, queue) = row_with(ui, v, icon::LIST_MUSIC, crate::tr!("queue-add"));
    if queue { Some(Pick::Queue(v.clone(), false)) } else { pick }
}

/// [`row`], with a button of its own on the thumbnail: whether that was clicked.
pub(super) fn row_with(ui: &mut Ui, v: &Video, glyph: char, tip: &str) -> (Option<Pick>, bool) {
    let w = ui.available_width();
    let thumb_w = (w * 0.44).min(168.0);
    let thumb_h = thumb_w * 9.0 / 16.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, thumb_h.max(82.0)), Sense::click());
    let resp = named(resp, &v.title).on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return (None, false);
    }
    let thumb = Rect::from_min_size(rect.min, vec2(thumb_w, thumb_h));
    picture(ui, &resp, v, thumb, theme::thumb_radius() * 1.2);
    let mut pick = clicked(ui, &resp, v);
    menu(&resp, v, None, &mut pick);
    let extra = v.mix.is_none() && corner_button(ui, &resp, thumb, 0, glyph, tip);
    let (x, tw) = (thumb.right() + 12.0, w - thumb_w - 12.0);
    let g = widgets::galley_wrapped_based(ui, &v.title, theme::semibold(13.5), theme::text(), tw, 2, None);
    let y = rect.top() + 1.0 + g.size().y + 4.0;
    ui.painter().galley(pos2(x, rect.top() + 1.0), g, theme::text());
    if channel_name(ui, pos2(x, y), &v.channel, v.channel_id.as_deref(), 12.5, tw) {
        pick = v.channel_id.clone().map(Pick::Channel);
    }
    widgets::text_at(ui, pos2(x, y + 18.0), &v.info, theme::regular(12.5), theme::text_dim(), tw);
    (pick, extra)
}

/// A channel's name, which opens it where its id is known: whether it was clicked.
pub(super) fn channel_name(ui: &mut Ui, at: egui::Pos2, name: &str, id: Option<&str>, size: f32, w: f32) -> bool {
    let g = widgets::galley(ui, name, theme::regular(size), Color32::PLACEHOLDER, w);
    let r = Rect::from_min_size(at, g.size());
    let resp = id.filter(|_| !name.is_empty()).map(|_| named(ui.interact(r, ui.scope_id().with("channel"), Sense::click()), name).on_hover_cursor(egui::CursorIcon::PointingHand));
    let h = resp.as_ref().map_or(0.0, |r| theme::anim_bool(ui.ctx(), r.id.with("h"), r.hovered(), 0.12));
    ui.painter().galley(at, g, theme::lerp_color(theme::text_dim(), theme::text(), h));
    resp.is_some_and(|r| r.clicked())
}

/// A card's thumbnail, with the video's length on it, or that it's on now.
fn picture(ui: &Ui, resp: &egui::Response, v: &Video, thumb: Rect, radius: f32) {
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
    widgets::paint_thumb(ui, thumb, &v.thumbs, radius, (thumb.width() * ui.ctx().pixels_per_point()) as u32);
    if h > 0.0 {
        ui.painter().rect_filled(thumb, radius, theme::shade(0.3 * h));
        widgets::play_triangle(ui, thumb.center(), 14.0, theme::with_alpha(Color32::WHITE, h));
    }
    if v.mix.is_some() {
        // More under it, and what it is.
        for (i, a) in [(1.0, 0.45), (2.0, 0.22)] {
            let edge = Rect::from_min_max(pos2(thumb.left() + radius + 6.0 * i, thumb.top() - 3.0 * i), pos2(thumb.right() - radius - 6.0 * i, thumb.top() - 3.0 * i + 2.0));
            ui.painter().rect_filled(edge, 1.0, theme::with_alpha(theme::text(), a));
        }
        let g = ui.painter().layout_no_wrap(crate::tr!("mix").to_owned(), theme::semibold(12.0), Color32::WHITE);
        let chip = Rect::from_min_size(thumb.max - g.size() - vec2(36.0, 14.0), g.size() + vec2(28.0, 4.0));
        ui.painter().rect_filled(chip, 4.0, theme::shade(0.8));
        widgets::icon_at(ui, pos2(chip.left() + 12.0, chip.center().y), icon::MIX, 13.0, Color32::WHITE);
        ui.painter().galley(chip.min + vec2(22.0, 2.0), g, Color32::WHITE);
        return widgets::focus_ring(ui, resp, thumb, radius);
    }
    if let Some(part) = super::next::watched(&v.id) {
        // As far as it's been watched, clear of the round corners.
        let line = Rect::from_min_max(pos2(thumb.left() + radius, thumb.bottom() - 4.0), pos2(thumb.right() - radius, thumb.bottom() - 1.0));
        ui.painter().rect_filled(line, 1.5, Color32::from_white_alpha(90));
        ui.painter().rect_filled(line.with_max_x(line.left() + line.width() * part.min(1.0)), 1.5, theme::RED);
    }
    let (said, fill) = match v.duration {
        _ if v.live => (crate::tr!("video-live").to_owned(), theme::RED),
        Some(d) => (super::fmt_time(d), theme::shade(0.8)),
        None => return widgets::focus_ring(ui, resp, thumb, radius),
    };
    let g = ui.painter().layout_no_wrap(said, theme::semibold(12.0), Color32::WHITE);
    let chip = Rect::from_min_size(thumb.max - g.size() - vec2(18.0, 14.0), g.size() + vec2(10.0, 4.0));
    ui.painter().rect_filled(chip, 4.0, fill);
    ui.painter().galley(chip.min + vec2(5.0, 2.0), g, Color32::WHITE);
    widgets::focus_ring(ui, resp, thumb, radius);
}

/// A channel's round picture.
pub(super) fn avatar(ui: &Ui, rect: Rect, url: Option<&str>) {
    ui.painter().circle_filled(rect.center(), rect.width() / 2.0, theme::glass_panel(0.1));
    if let Some(url) = url {
        let px = (rect.width() * ui.ctx().pixels_per_point()) as u32;
        let all = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        widgets::paint_remote(ui, &crate::model::sized_for(url, px.next_multiple_of(88), false), rect, rect.width() / 2.0, all, Color32::WHITE);
    }
}

/// A channel, with a button to follow it: whether it's to be opened.
pub(super) fn channel_row(app: &mut App, ui: &mut Ui, c: &Channel) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 84.0), Sense::click());
    let resp = named(resp, &c.name).on_hover_cursor(egui::CursorIcon::PointingHand);
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let h = theme::anim_bool(ui.ctx(), resp.id.with("h"), resp.hovered(), 0.15);
    let radius = theme::corner(14.0);
    ui.painter().rect_filled(rect, radius, theme::glass(0.05 + 0.05 * h));
    let pic = Rect::from_center_size(pos2(rect.left() + 46.0, rect.center().y), Vec2::splat(56.0));
    avatar(ui, pic, c.avatar.as_deref());
    let follow = super::yours::follow_chip(app, ui, pos2(rect.right() - 50.0, rect.center().y), c, rect.width() < 420.0);
    let (x, w) = (pic.right() + 16.0, rect.width() - 156.0 - follow);
    widgets::text_at(ui, pos2(x, rect.center().y - if c.meta.is_empty() { 10.0 } else { 21.0 }), &c.name, theme::semibold(16.0), theme::text(), w);
    widgets::text_at(ui, pos2(x, rect.center().y + 3.0), &c.meta, theme::regular(13.0), theme::text_dim(), w);
    widgets::icon_at(ui, pos2(rect.right() - 26.0, rect.center().y), icon::CHEVRON_RIGHT, 18.0, theme::text_dim());
    widgets::focus_ring(ui, &resp, rect, radius);
    resp.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some(ids: &[&str], more: Option<&str>) -> Listing {
        Listing { videos: ids.iter().map(|id| Video { id: (*id).to_owned(), ..Default::default() }).collect(), more: more.map(str::to_owned), ..Default::default() }
    }

    #[test]
    fn the_next_part_goes_after_with_none_twice_and_ends() {
        let mut l = Listing::default();
        l.add(some(&["a", "b"], Some("1")));
        l.add(some(&["b", "c"], Some("2")));
        assert_eq!(l.videos.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
        assert_eq!(l.more.as_deref(), Some("2"));
        l.add(some(&["c"], Some("3")));
        assert_eq!(l.more, None, "nothing new: no asking for ever");
    }
}

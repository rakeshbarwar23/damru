//! A channel's page: who it is, and its videos, Shorts, streams and playlists, in the order
//! wanted, or what's in it for some words.

use egui::{Rect, RichText, Sense, Ui, Vec2, pos2, vec2};

use super::videos::{self, Pick};
use super::widgets::{self, named};
use super::{Action, App, Page};
use crate::browse::Channel;
use crate::theme::{self, icon};

impl Page {
    /// Whose page it is, if it's a channel's.
    fn channel_key(&self) -> Option<&str> {
        match self {
            Self::Channel(k) | Self::ChannelShorts(k) | Self::ChannelLive(k) | Self::ChannelPlaylists(k) | Self::ChannelSearch(k, _) => Some(k),
            _ => None,
        }
    }
}

/// `page`, which is the channel `key`'s.
pub(super) fn page(app: &mut App, ui: &mut Ui, page: &Page, key: &str) {
    app.list(page);
    // Going from one part to another, the head stays while that's on its way.
    let whose = app.lists.iter().rev().filter(|(p, _)| p.channel_key() == Some(key)).find_map(|(_, l)| l.got.channel.clone());
    if let Some(c) = whose {
        head(app, ui, &c);
        ui.add_space(20.0);
        tabs(app, ui, page, key, &c);
        ui.add_space(20.0);
    }
    let Some((_, l)) = app.lists.last() else { return };
    let (sorts, sort, any) = (l.got.sorts.clone(), l.sort, !l.got.videos.is_empty());
    let mut play = false;
    if sorts.len() > 1 || any {
        let mut to = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            play = any && widgets::pill(ui, crate::tr!("play-all"), Some(icon::PLAY), false).clicked();
            for (i, (name, _)) in sorts.iter().enumerate() {
                if widgets::pill(ui, name, None, i == sort).clicked() && i != sort {
                    to = Some(i);
                }
            }
        });
        if let Some(i) = to {
            app.resort(page, i);
        }
        ui.add_space(20.0);
    }
    let Some((_, l)) = app.lists.last() else { return };
    let all = if play { l.got.videos.clone() } else { Vec::new() };
    let mut pick: Option<Pick> = None;
    let mut open = None;
    match page {
        Page::ChannelShorts(_) => pick = super::shorts::grid(ui, &l.got.shorts, "channel-shorts"),
        Page::ChannelPlaylists(_) => open = videos::playlists(ui, &l.got.playlists),
        _ => {
            pick = videos::grid(ui, &l.got.videos, "channel", false, None);
            if !l.got.playlists.is_empty() {
                ui.add_space(26.0);
                super::yours::heading(ui, crate::tr!("playlists"), None);
                open = videos::playlists(ui, &l.got.playlists);
            }
        }
    }
    videos::foot(app, ui, page);
    if play {
        app.play_all(all);
    } else if let Some(p) = open {
        app.actions.push(Action::Go(p));
    } else if let Some(p) = pick {
        p.run(app);
    }
}

/// The parts it has, and a box to search it with.
fn tabs(app: &mut App, ui: &mut Ui, page: &Page, key: &str, c: &Channel) {
    let k = || key.to_owned();
    let all = [
        (true, crate::tr!("channel-videos"), Page::Channel(k())),
        (c.shorts && app.shorts.show, crate::tr!("shorts"), Page::ChannelShorts(k())),
        (c.live, crate::tr!("channel-live"), Page::ChannelLive(k())),
        (c.playlists, crate::tr!("playlists"), Page::ChannelPlaylists(k())),
    ];
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
        for (has, name, to) in all {
            if (has || to == *page) && widgets::pill(ui, name, None, to == *page).clicked() && to != *page {
                app.actions.push(Action::Go(to));
            }
        }
        find_box(app, ui, page, key);
    });
}

fn find_box(app: &mut App, ui: &mut Ui, page: &Page, key: &str) {
    let hint = crate::tr!("channel-find");
    let id = egui::Id::unique(("channel-find", key));
    let searched = if let Page::ChannelSearch(_, q) = page { q.as_str() } else { "" };
    let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| searched.to_owned());
    let (r, _) = ui.allocate_exact_size(vec2(230.0, 36.0), Sense::hover());
    // Painted first, so the text goes over it.
    let back = ui.painter().add(egui::Shape::Noop);
    let inner = Rect::from_min_max(r.min + vec2(38.0, 3.0), r.max - vec2(14.0, 3.0));
    let edit = ui.put(
        inner,
        egui::TextEdit::singleline(&mut text)
            .id(id.with("edit"))
            .hint_text(RichText::new(hint).color(theme::text_faint()))
            .font(theme::regular(14.0))
            .frame(egui::Frame::NONE)
            .align(egui::Align2::LEFT_CENTER)
            .desired_width(inner.width()),
    );
    let edit = named(edit, hint);
    let on = theme::anim_bool(ui.ctx(), id.with("focus"), edit.has_focus(), 0.15);
    ui.painter().set(back, egui::Shape::rect_filled(r, 18.0, theme::glass(0.07 + 0.05 * on)));
    widgets::icon_at(ui, pos2(r.left() + 20.0, r.center().y), icon::SEARCH, 15.0, theme::text_dim());
    if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        let q = text.trim();
        let to = if q.is_empty() { Page::Channel(key.to_owned()) } else { Page::ChannelSearch(key.to_owned(), q.to_owned()) };
        app.actions.push(Action::Go(to));
    }
    ui.data_mut(|d| d.insert_temp(id, text));
}

fn head(app: &mut App, ui: &mut Ui, c: &Channel) {
    let w = ui.available_width();
    ui.add_space(14.0);
    if let Some(banner) = &c.banner {
        // As wide and flat as YouTube's: about six to one.
        let (r, _) = ui.allocate_exact_size(vec2(w, (w / 6.2).min(210.0)), Sense::hover());
        let radius = theme::thumb_radius() * 1.5;
        ui.painter().rect_filled(r, radius, theme::glass_panel(0.07));
        widgets::paint_cover(ui, banner, r, radius);
        ui.add_space(18.0);
    }
    let (r, _) = ui.allocate_exact_size(vec2(w, 96.0), Sense::hover());
    let pic = Rect::from_min_size(r.min, Vec2::splat(96.0));
    videos::avatar(ui, pic, c.avatar.as_deref());
    let follow = super::yours::follow_chip(app, ui, pos2(r.right(), r.top() + 26.0), c, w < 460.0);
    let (x, tw) = (pic.right() + 20.0, w - 116.0);
    widgets::text_at(ui, pos2(x, r.top() + 4.0), &c.name, theme::bold(28.0), theme::text(), (tw - follow - 16.0).max(40.0));
    widgets::text_at(ui, pos2(x, r.top() + 44.0), &c.meta, theme::regular(13.5), theme::text_dim(), tw);
    // What it says of itself: a line, or all of it once asked for.
    let about = c.about.trim();
    if about.is_empty() {
        return;
    }
    let id = egui::Id::unique(("channel-about", &c.id));
    let open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
    let what = if open { crate::tr!("channel-less") } else { crate::tr!("channel-more") };
    let g = widgets::galley(ui, what, theme::semibold(13.5), theme::text(), 200.0);
    let long = about.lines().count() > 1 || about.chars().count() > 110;
    let room = if long { (tw - g.size().x - 12.0).max(40.0) } else { tw };
    let line = if open { Rect::from_min_size(pos2(x, r.top() + 66.0), Vec2::ZERO) } else { widgets::text_at(ui, pos2(x, r.top() + 66.0), about.lines().next().unwrap_or_default(), theme::regular(13.5), theme::text_dim(), room) };
    if long {
        let at = Rect::from_min_size(pos2(line.right() + if open { 0.0 } else { 10.0 }, r.top() + 66.0), g.size());
        let resp = named(ui.interact(at.expand(6.0), id.with("more"), Sense::click()), what).on_hover_cursor(egui::CursorIcon::PointingHand);
        ui.painter().galley(at.min, g, theme::text());
        if resp.clicked() {
            ui.data_mut(|d| d.insert_temp(id, !open));
        }
    }
    if open {
        ui.add_space(14.0);
        ui.add(egui::Label::new(RichText::new(about).font(theme::regular(14.0)).color(theme::text_dim())).wrap().selectable(true));
    }
}

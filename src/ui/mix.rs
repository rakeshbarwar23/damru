//! Mixes, which YouTube makes from a song or a video and which go on without an end; YouTube's
//! charts; and the topics Home can be narrowed to.

use egui::{Rect, RichText, Sense, Ui, Vec2, pos2, vec2};

use super::videos::{self, Pick};
use super::widgets::{self, named};
use super::yours::{self, Card, Chip};
use super::{Action, App, Page};
use crate::account::Shelf;
use crate::backend::Req;
use crate::model::Video;
use crate::theme::{self, icon};

/// So near the end of a mix, more of it is asked for.
const NEAR: usize = 3;
/// How many of what's to come in it show beside the video.
const SHOWN: usize = 8;

/// The mix that plays.
pub(super) struct Mix {
    id: String,
    name: String,
    list: Vec<Video>,
    at: usize,
    /// More of it is on its way; there's no more.
    waits: bool,
    done: bool,
}

impl Mix {
    fn new(id: String, name: String, first: Video) -> Self {
        Self { id, name, list: vec![first], at: 0, waits: false, done: false }
    }

    pub fn after(&self) -> Option<&Video> {
        self.list.get(self.at + 1)
    }

    /// `more` of it, after what's there: whether any was new.
    fn extend(&mut self, more: Vec<Video>) -> bool {
        let had = self.list.len();
        for v in more {
            match self.list.iter_mut().find(|o| o.id == v.id) {
                // The first came with the mix's own name.
                Some(o) if o.title.is_empty() || o.duration.is_none() => *o = v,
                Some(_) => {}
                None => self.list.push(v),
            }
        }
        self.list.len() > had
    }
}

impl App {
    /// `video` is about to play: with a mix it starts one, and out of the one that plays it ends
    /// it, but for what's queued in between.
    pub(super) fn mix_for(&mut self, video: &mut Video) {
        if let Some(id) = video.mix.take() {
            let name = if video.title.starts_with("Mix") { video.title.clone() } else { format!("{} – {}", crate::tr!("mix"), video.title) };
            if video.title.starts_with("Mix") {
                // That's the mix's: its own comes with it.
                (video.title, video.channel) = Default::default();
            }
            self.mix = Some(Mix::new(id, name, video.clone()));
        } else if let Some(m) = &mut self.mix {
            match m.list.iter().position(|v| v.id == video.id) {
                Some(at) => m.at = at,
                None if self.queue.iter().any(|q| q.id == video.id) => {}
                None => self.mix = None,
            }
        }
        self.more_mix();
    }

    fn more_mix(&mut self) {
        let Some(m) = &mut self.mix else { return };
        if m.waits || m.done || m.at + NEAR < m.list.len() {
            return;
        }
        let Some(last) = m.list.last() else { return };
        m.waits = true;
        self.backend.request(Req::Mix { id: m.id.clone(), video: last.id.clone() });
    }

    pub(super) fn on_mix(&mut self, id: &str, video: &str, found: Result<(String, Vec<Video>), String>) {
        let Some(m) = self.mix.as_mut().filter(|m| m.id == id && m.list.last().is_some_and(|v| v.id == video)) else { return };
        m.waits = false;
        match found {
            Ok((name, more)) => {
                if !name.is_empty() {
                    m.name = name;
                }
                m.done = !m.extend(more);
            }
            Err(e) => {
                m.done = true;
                if m.list.len() == 1 {
                    self.mix = None;
                    self.toast(e);
                }
            }
        }
    }

    /// A mix plays and has more to come.
    pub(super) fn mixing(&self) -> bool {
        self.mix.as_ref().is_some_and(|m| m.after().is_some())
    }
}

/// Beside the video: the mix's name, and what comes next in it.
pub(super) fn list(app: &mut App, ui: &mut Ui) -> Option<Pick> {
    let m = app.mix.as_ref()?;
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
    widgets::icon_at(ui, pos2(head.left() + 9.0, head.top() + 11.0), icon::MIX, 18.0, theme::text());
    widgets::text_at(ui, pos2(head.left() + 26.0, head.top()), &m.name, theme::bold(17.0), theme::text(), head.width() - 60.0);
    let x = pos2(head.right() - 12.0, head.top() + 11.0);
    let stop = named(ui.interact(Rect::from_center_size(x, Vec2::splat(26.0)), ui.scope_id().with("mix-stop"), Sense::click()), crate::tr!("mix-stop")).on_hover_text(crate::tr!("mix-stop")).on_hover_cursor(egui::CursorIcon::PointingHand);
    widgets::icon_at(ui, x, icon::X, 16.0, if stop.hovered() { theme::text() } else { theme::text_dim() });
    ui.add_space(10.0);
    let mut pick = None;
    for v in m.list.iter().skip(m.at + 1).take(SHOWN) {
        pick = ui.push_id(("mixed", &v.id), |ui| videos::row(ui, v)).inner.or(pick);
        ui.add_space(12.0);
    }
    if m.waits && m.after().is_none() {
        ui.vertical_centered(widgets::loader);
    }
    ui.add_space(10.0);
    if stop.clicked() {
        app.mix = None;
    }
    pick
}

// ------------------------------------------------------------------ Home's topics

/// Home of the account: all of it, or a topic's.
pub(super) fn for_you(app: &mut App, ui: &mut Ui, again: bool) {
    let all = Page::Shelf(Shelf::ForYou);
    // They come with the whole list, and what asks for each goes out of use with it.
    let topics = app.lists.iter().find(|(p, _)| *p == all).map(|(_, l)| l.got.topics.clone()).unwrap_or_default();
    if app.topic.as_ref().is_some_and(|t| !topics.contains(t)) {
        app.topic = None;
    }
    if !topics.is_empty() {
        topic_row(app, ui, &topics);
        ui.add_space(20.0);
    }
    let page = app.topic.clone().map_or(all.clone(), |(name, token)| Page::Topic(name, token));
    if page != all {
        // Kept among those used last, or the topics would go with it.
        app.list(&all);
    }
    super::account::shelf(app, ui, &page, again, None);
}

/// As many as fit in a line, and the rest once they're asked for.
fn topic_row(app: &mut App, ui: &mut Ui, topics: &[(String, String)]) {
    const GAP: f32 = 8.0;
    let room = ui.available_width();
    let w = |ui: &Ui, s: &str| yours::chip_w(ui, None, s) + GAP;
    let more = w(ui, crate::tr!("topics-more")).max(w(ui, crate::tr!("topics-less")));
    let mut used = w(ui, crate::tr!("topics-all"));
    let fit = topics.iter().take_while(|(name, _)| { used += w(ui, name); used + more <= room }).count();
    // The one picked is always in sight.
    let picked = app.topic.as_ref().and_then(|t| topics.iter().position(|o| o == t));
    let open = app.topics_open || picked.is_some_and(|i| i >= fit);
    let mut to = None;
    let mut toggled = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(GAP, GAP);
        let one = |ui: &mut Ui, name: &str, on: bool| {
            let (r, _) = ui.allocate_exact_size(vec2(yours::chip_w(ui, None, name), 36.0), Sense::hover());
            yours::chip(ui, r.right_center(), None, name, name, if on { Chip::Main } else { Chip::Plain }).clicked()
        };
        if one(ui, crate::tr!("topics-all"), app.topic.is_none()) {
            to = Some(None);
        }
        for t in topics.iter().take(if open { topics.len() } else { fit }) {
            if one(ui, &t.0, app.topic.as_ref() == Some(t)) {
                to = Some(Some(t.clone()));
            }
        }
        if fit < topics.len() && one(ui, if open { crate::tr!("topics-less") } else { crate::tr!("topics-more") }, false) {
            toggled = true;
        }
    });
    if toggled {
        app.topics_open = !open;
        if open && picked.is_some_and(|i| i >= fit) {
            app.topic = None;
        }
    }
    if let Some(t) = to {
        app.topic = t;
        app.to_top = true;
    }
}

// ------------------------------------------------------------------ charts

/// YouTube's charts, here: the music's as lists to open, or the videos most hyped.
pub(super) fn charts(app: &mut App, ui: &mut Ui, hyped: bool) {
    let page = Page::Charts { hyped };
    let right = yours::title_row(ui, crate::tr!("charts"));
    if yours::again_button(ui, right, false) {
        app.drop_list(&page);
    }
    ui.add_space(14.0);
    let to = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let music = widgets::pill(ui, crate::tr!("charts-music"), None, !hyped).clicked();
        let hype = widgets::pill(ui, crate::tr!("charts-hyped"), None, hyped).clicked();
        music && hyped || hype && !hyped
    });
    if to.inner {
        app.actions.push(Action::Go(Page::Charts { hyped: !hyped }));
    }
    ui.add_space(20.0);
    if hyped {
        ui.label(RichText::new(crate::tr!("charts-hyped-desc")).font(theme::regular(14.0)).color(theme::text_dim()));
        ui.add_space(18.0);
    }
    app.list(&page);
    let Some((_, l)) = app.lists.last() else { return };
    let (mut pick, mut open, mut whole) = (None, None, None);
    for (name, all) in &l.got.charts {
        yours::heading(ui, name, None);
        let cards: Vec<Card> = all.iter().map(|p| Card { id: egui::Id::unique(("chart", &p.id)), name: &p.name, count: p.count.clone(), picture: p.picture.clone() }).collect();
        if let Some(i) = yours::playlist_cards(ui, &cards) {
            open = Some(Page::Chart { id: all[i].id.clone(), name: all[i].name.clone() });
        }
        ui.add_space(26.0);
    }
    for (name, all) in &l.got.shelves {
        let id = egui::Id::unique(("chart-whole", name));
        let row = videos::columns(ui.available_width());
        let shown = if ui.data(|d| d.get_temp(id)).unwrap_or(false) { all.len() } else { row.min(all.len()) };
        let label = if shown < all.len() { crate::tr!("topics-more") } else { crate::tr!("topics-less") };
        if yours::heading(ui, name, (all.len() > row).then_some(label)) {
            whole = Some((id, shown < all.len()));
        }
        pick = videos::grid(ui, &all[..shown], name, true, None).or(pick);
        ui.add_space(26.0);
    }
    if let Some((id, on)) = whole {
        ui.data_mut(|d| d.insert_temp(id, on));
    }
    videos::foot(app, ui, &page);
    if let Some(p) = open {
        app.actions.push(Action::Go(p));
    }
    if let Some(p) = pick {
        p.run(app);
    }
}

/// One chart, or anyone's playlist, in its order.
pub(super) fn chart(app: &mut App, ui: &mut Ui, page: &Page, id: &str, name: &str) {
    let right = yours::title_row(ui, name);
    if yours::again_button(ui, right, false) {
        app.drop_list(page);
    }
    ui.add_space(14.0);
    app.list(page);
    let Some((_, l)) = app.lists.last() else { return };
    let all = &l.got.videos;
    let play = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let play = !all.is_empty() && widgets::pill(ui, crate::tr!("play-all"), Some(icon::PLAY), true).clicked();
        if widgets::pill(ui, crate::tr!("ui-copy-link"), Some(icon::LINK), false).clicked() {
            ui.ctx().copy_text(format!("https://www.youtube.com/playlist?list={id}"));
        }
        play
    });
    let play = play.inner;
    ui.add_space(20.0);
    let mut pick = None;
    for (i, v) in all.iter().enumerate() {
        ui.push_id(&v.id, |ui| {
            let r = ui.available_rect_before_wrap();
            let n = widgets::galley(ui, &(i + 1).to_string(), theme::bold(18.0), theme::text_dim(), 44.0);
            ui.painter().galley(pos2(r.left() + 20.0 - n.size().x / 2.0, r.top() + 36.0), n, theme::text_dim());
            let mut row = ui.new_child(egui::UiBuilder::new().max_rect(r.with_min_x(r.left() + 48.0)));
            pick = videos::row(&mut row, v).or(pick.take());
            let h = row.min_rect().height();
            ui.allocate_space(vec2(ui.available_width(), h));
        });
        ui.add_space(12.0);
    }
    let videos = if play { all.clone() } else { Vec::new() };
    videos::foot(app, ui, page);
    if play {
        app.play_all(videos);
    } else if let Some(p) = pick {
        p.run(app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(id: &str, title: &str) -> Video {
        Video { id: id.into(), title: title.into(), duration: (!title.is_empty()).then_some(200), ..Default::default() }
    }

    #[test]
    fn a_mix_goes_on_with_what_it_hasnt_had_and_ends_with_nothing_new() {
        let mut m = Mix::new("RDa".into(), "Mix".into(), video("a", ""));
        assert!(m.after().is_none());
        assert!(m.extend(vec![video("a", "A"), video("b", "B"), video("c", "C")]));
        assert_eq!((m.list[0].title.as_str(), m.after().map(|v| v.id.as_str())), ("A", Some("b")));
        assert!(m.extend(vec![video("c", "C"), video("d", "D")]));
        assert_eq!(m.list.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), ["a", "b", "c", "d"]);
        assert!(!m.extend(vec![video("b", "B")]));
    }
}

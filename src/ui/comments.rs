//! A video's comments under its description: the top ones or the newest, with their replies
//! opening under them. To read only.

use std::collections::{HashMap, HashSet};

use egui::{Color32, Rect, RichText, Sense, Ui, Vec2, pos2, vec2};

use super::videos::{self, Pick};
use super::widgets::{self, named};
use super::{App, watch};
use crate::backend::Req;
use crate::comments::{Comment, Part};
use crate::theme::{self, icon};

const HEART: &str = "M20.84 4.61a5.5 5.5 0 0 0-7.78 0L12 5.67l-1.06-1.06a5.5 5.5 0 0 0-7.78 7.78l1.06 1.06L12 21.23l7.78-7.78 1.06-1.06a5.5 5.5 0 0 0 0-7.78z";
/// A longer one shows its start: characters, and lines.
const BRIEF: (usize, usize) = (420, 7);
/// This far above the end of the list, the next of it is asked for.
const AHEAD: f32 = 700.0;

#[derive(Default)]
struct List {
    got: Vec<Comment>,
    more: Option<String>,
    /// The token it waits for an answer to.
    waits: Option<String>,
    error: Option<String>,
}

/// What's here of the video's comments.
#[derive(Default)]
pub(super) struct Talk {
    all: List,
    /// They've been asked for.
    begun: bool,
    count: String,
    sorts: Option<[String; 2]>,
    newest: bool,
    /// Replies, by the comment they're to, and those showing.
    threads: HashMap<String, List>,
    open: HashSet<String>,
    /// Long ones shown whole.
    whole: HashSet<String>,
    /// Unfolded, where they come before what's up next.
    unfolded: bool,
}

impl Talk {
    /// How many there are, once they've said.
    pub(super) fn count(&self) -> &str {
        &self.count
    }
}

impl List {
    fn take(&mut self, part: Part) {
        for c in part.list {
            if !self.got.iter().any(|o| o.id == c.id) {
                self.got.push(c);
            }
        }
        self.more = part.more;
    }
}

impl App {
    /// Asks for what `token` stands for: of the video's comments, or of the replies `to` one.
    fn ask_comments(&mut self, token: String, to: Option<String>) {
        let l = match &to {
            Some(id) => self.talk.threads.entry(id.clone()).or_default(),
            None => &mut self.talk.all,
        };
        if l.waits.as_ref() == Some(&token) {
            return;
        }
        l.waits = Some(token.clone());
        l.error = None;
        let video = self.current_id().unwrap_or_default().to_owned();
        self.backend.request(Req::Comments { token, to, video, ask: self.asks });
    }

    pub(super) fn on_comments(&mut self, token: &str, to: Option<&str>, found: Result<Part, String>) {
        let t = &mut self.talk;
        let l = match to {
            Some(id) => t.threads.entry(id.to_owned()).or_default(),
            None => &mut t.all,
        };
        // The other order was picked meanwhile.
        if l.waits.as_deref() != Some(token) {
            return;
        }
        l.waits = None;
        match found {
            Ok(part) => {
                if to.is_none() {
                    if !part.count.is_empty() {
                        t.count.clone_from(&part.count);
                    }
                    t.sorts = part.sorts.clone().or(t.sorts.take());
                }
                l.take(part);
            }
            Err(e) => {
                l.error = Some(e);
                // What to try again.
                l.more = Some(token.to_owned());
            }
        }
    }
}

/// What was clicked in the comments.
enum Did {
    Pick(Pick),
    Goes(crate::browse::Goes),
    /// Replies shown or put away; the token they're asked for with, the first time.
    Open(String, Option<String>),
    More(String, String),
    Whole(String),
}

/// `folds`: there's more after them, so they start as a line to open.
pub(super) fn section(app: &mut App, ui: &mut Ui, folds: bool) -> Option<Pick> {
    let Some(Ok(d)) = &app.details else { return None };
    let start = d.comments.clone();
    let count = if app.talk.count.is_empty() { start.count.clone() } else { app.talk.count.clone() };
    let open = !folds || app.talk.unfolded;

    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
    let title = widgets::text_at(ui, head.min, crate::tr!("comments"), theme::bold(17.0), theme::text(), head.width());
    let after = widgets::text_at(ui, pos2(title.right() + 10.0, head.top() + 3.0), &count, theme::regular(13.5), theme::text_dim(), 120.0);
    if folds && start.token.is_some() {
        let r = head.with_max_x(after.right().max(title.right()) + 34.0);
        let resp = named(ui.interact(r, ui.scope_id().with("comments-fold"), Sense::click()), crate::tr!("comments")).on_hover_cursor(egui::CursorIcon::PointingHand);
        widgets::icon_at(ui, pos2(r.right() - 14.0, title.center().y), if open { icon::CHEVRON_UP } else { icon::CHEVRON_DOWN }, 17.0, if resp.hovered() { theme::text() } else { theme::text_dim() });
        if resp.clicked() {
            app.talk.unfolded = !open;
        }
    }
    let Some(token) = start.token else {
        ui.add_space(6.0);
        let said = if start.instead.is_empty() { crate::tr!("comments-none") } else { &start.instead };
        ui.label(RichText::new(said).font(theme::regular(13.5)).color(theme::text_dim()));
        return None;
    };
    if !open {
        return None;
    }
    if let Some(sorts) = app.talk.sorts.clone() {
        let mut right = head.right();
        for (i, label) in [crate::tr!("comments-top"), crate::tr!("comments-newest")].into_iter().enumerate().rev() {
            let on = app.talk.newest == (i == 1);
            let g = ui.painter().layout_no_wrap(label.to_owned(), theme::semibold(13.0), Color32::PLACEHOLDER);
            let r = Rect::from_min_size(pos2(right - g.size().x, head.top() + 4.0), g.size());
            let resp = named(ui.interact(r.expand2(vec2(6.0, 5.0)), ui.scope_id().with(("sort", i)), Sense::click()), label).on_hover_cursor(egui::CursorIcon::PointingHand);
            ui.painter().galley(r.min, g, if on || resp.hovered() { theme::text() } else { theme::text_faint() });
            right = r.left() - 18.0;
            if resp.clicked() && !on {
                app.talk.newest = i == 1;
                app.talk.all = List::default();
                app.talk.threads.clear();
                app.talk.open.clear();
                app.ask_comments(sorts[i].clone(), None);
            }
        }
    }
    ui.add_space(12.0);
    // Only once they'd be seen.
    if !app.talk.begun && ui.cursor().top() < ui.clip_rect().bottom() + 100.0 {
        app.talk.begun = true;
        app.ask_comments(token, None);
    }

    let accent = app.accent_color();
    let mut did = None;
    for c in &app.talk.all.got {
        did = ui.push_id(&c.id, |ui| one(ui, &app.talk, c, 36.0, accent)).inner.or(did);
    }
    end(ui, &app.talk.all, did.is_none()).inspect(|t| app.ask_comments(t.clone(), None));
    match did? {
        Did::Pick(p) => return Some(p),
        Did::Goes(to) => return watch::follow_link(app, ui, to),
        Did::Open(id, token) => {
            if !app.talk.open.remove(&id) {
                if let Some(t) = token.filter(|_| !app.talk.threads.contains_key(&id)) {
                    app.ask_comments(t, Some(id.clone()));
                }
                app.talk.open.insert(id);
            }
        }
        Did::More(id, token) => app.ask_comments(token, Some(id)),
        Did::Whole(id) => {
            app.talk.whole.insert(id);
        }
    }
    None
}

/// What's at the end of the list: the next of it to ask for, once that's near or wanted.
fn end(ui: &mut Ui, l: &List, may: bool) -> Option<String> {
    if let Some(why) = &l.error {
        ui.label(RichText::new(why).font(theme::regular(13.5)).color(theme::text_dim()));
        ui.add_space(8.0);
        return widgets::pill(ui, crate::tr!("ui-try-again"), None, false).clicked().then(|| l.more.clone()).flatten();
    }
    if l.waits.is_some() {
        ui.vertical_centered(widgets::loader);
        return None;
    }
    l.more.clone().filter(|_| may && ui.cursor().top() < ui.clip_rect().bottom() + AHEAD)
}

/// A comment, with a picture `pic` wide, and its replies if they're open.
fn one(ui: &mut Ui, talk: &Talk, c: &Comment, pic: f32, accent: Color32) -> Option<Did> {
    let mut did = None;
    let top = ui.cursor().min;
    let at = Rect::from_min_size(top + vec2(0.0, 2.0), Vec2::splat(pic));
    if ui.is_rect_visible(at) {
        videos::avatar(ui, at, c.avatar.as_deref());
    }
    let indent = pic + 12.0;
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_max(pos2(top.x + indent, top.y), pos2(ui.max_rect().right(), f32::INFINITY))));
    {
        let ui = &mut child;
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let w = ui.available_width();
        if c.pinned {
            let (r, _) = ui.allocate_exact_size(vec2(w, 18.0), Sense::hover());
            widgets::icon_at(ui, pos2(r.left() + 6.0, r.center().y - 1.0), icon::PIN, 12.0, theme::text_dim());
            widgets::text_at(ui, pos2(r.left() + 17.0, r.top() + 1.0), crate::tr!("comment-pinned"), theme::regular(12.0), theme::text_dim(), w);
        }
        let (r, _) = ui.allocate_exact_size(vec2(w, 20.0), Sense::hover());
        let g = widgets::galley(ui, &c.author, theme::semibold(13.0), Color32::PLACEHOLDER, (w - 110.0).max(60.0));
        let name = Rect::from_min_size(r.min + vec2(if c.creator { 8.0 } else { 0.0 }, 1.0), g.size());
        let resp = named(ui.interact(name, ui.scope_id().with("author"), Sense::click()), &c.author).on_hover_cursor(egui::CursorIcon::PointingHand);
        if c.creator {
            // Whose video it is.
            ui.painter().rect_filled(name.expand2(vec2(8.0, 1.0)), 9.0, theme::glass(0.22));
        }
        ui.painter().galley(name.min, g, theme::text());
        if resp.clicked() && !c.channel_id.is_empty() {
            did = Some(Did::Pick(Pick::Channel(c.channel_id.clone())));
        }
        let x = name.right() + if c.creator { 16.0 } else { 8.0 };
        widgets::text_at(ui, pos2(x, r.top() + 2.0), &c.when, theme::regular(12.0), theme::text_dim(), (r.right() - x).max(0.0));
        ui.add_space(2.0);

        let short = if talk.whole.contains(&c.id) { None } else { Some(watch::brief(&c.text, BRIEF.0, BRIEF.1)).filter(|s| *s != c.text) };
        if let Some(to) = watch::linked(ui, short.as_ref().unwrap_or(&c.text), theme::text(), accent) {
            did = Some(Did::Goes(to));
        }
        if short.is_some() {
            ui.add_space(4.0);
            if link(ui, crate::tr!("video-more"), theme::text_dim()) {
                did = Some(Did::Whole(c.id.clone()));
            }
        }

        if !c.likes.is_empty() || c.hearted {
            ui.add_space(5.0);
            let (r, _) = ui.allocate_exact_size(vec2(w, 18.0), Sense::hover());
            let mut x = r.left();
            if !c.likes.is_empty() {
                widgets::icon_at(ui, pos2(x + 7.0, r.center().y), icon::THUMBS_UP, 13.0, theme::text_dim());
                x = widgets::text_at(ui, pos2(x + 20.0, r.top() + 1.0), &c.likes, theme::regular(12.5), theme::text_dim(), 80.0).right() + 14.0;
            }
            if c.hearted {
                super::vector::lucide(ui, HEART, pos2(x + 7.0, r.center().y), 13.0, theme::RED);
                let heart = Rect::from_center_size(pos2(x + 7.0, r.center().y), Vec2::splat(18.0));
                named(ui.interact(heart, ui.scope_id().with("heart"), Sense::hover()), crate::tr!("comment-hearted")).on_hover_text(crate::tr!("comment-hearted"));
            }
        }
        if c.thread.is_some() || talk.threads.contains_key(&c.id) {
            let open = talk.open.contains(&c.id);
            ui.add_space(6.0);
            let label = match (open, c.replies.as_str()) {
                (true, _) => crate::tr!("comment-hide-replies").to_owned(),
                (_, "") => crate::tr!("comment-replies").to_owned(),
                (_, "1") => crate::tr!("comment-reply").to_owned(),
                (_, n) => crate::tr!("comment-replies-count", count = n),
            };
            if link(ui, &label, accent) {
                did = Some(Did::Open(c.id.clone(), c.thread.clone()));
            }
            if open && let Some(l) = talk.threads.get(&c.id) {
                ui.add_space(10.0);
                for r in &l.got {
                    did = ui.push_id(&r.id, |ui| one(ui, talk, r, 24.0, accent)).inner.or(did);
                }
                // The next of the replies only when asked: they're not at the page's end.
                if let Some(why) = &l.error {
                    ui.label(RichText::new(why).font(theme::regular(13.0)).color(theme::text_dim()));
                    ui.add_space(4.0);
                }
                if l.waits.is_some() {
                    ui.vertical_centered(widgets::loader);
                } else if let Some(more) = &l.more
                    && link(ui, if l.error.is_some() { crate::tr!("ui-try-again") } else { crate::tr!("comment-more-replies") }, accent)
                {
                    did = Some(Did::More(c.id.clone(), more.clone()));
                }
            }
        }
    }
    let h = child.min_rect().height().max(pic + 4.0);
    ui.allocate_space(vec2(ui.available_width(), h + 18.0));
    did
}

/// Words to click: whether they were.
fn link(ui: &mut Ui, label: &str, color: Color32) -> bool {
    let resp = ui.add(egui::Label::new(RichText::new(label).font(theme::semibold(13.0)).color(color)).sense(Sense::click()).selectable(false));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

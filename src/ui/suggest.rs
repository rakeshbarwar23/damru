//! Under the search box: what was searched for lately, and what YouTube makes of what's typed.

use egui::{Key, Modifiers, Rect, Sense, Ui, Vec2, pos2, vec2};

use super::widgets::{self, named};
use super::{Action, App, Page};
use crate::theme::{self, icon};

/// How many searches are kept, and how many lines show.
const KEPT: usize = 30;
const SHOWN: usize = 10;
/// Typing has to rest this long before YouTube is asked, seconds.
const REST: f64 = 0.16;
const ROW: f32 = 36.0;

#[derive(Default)]
pub(super) struct Suggest {
    /// The last searches, the newest first.
    recent: Vec<String>,
    /// What YouTube offered, and for what.
    found: (String, Vec<String>),
    /// What was last asked about, and what's typed since when.
    asked: String,
    typed: (String, f64),
    /// The line gone to with the arrows.
    at: Option<usize>,
    /// The list shows, and the pointer's over it.
    open: bool,
    over: bool,
}

/// A line of the list; `recent`: searched for before.
#[derive(Clone, Debug, PartialEq)]
struct Line {
    text: String,
    recent: bool,
}

impl Suggest {
    pub fn load(saved: Option<String>) -> Self {
        Self { recent: saved.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default(), ..Default::default() }
    }

    pub fn saved(&self) -> String {
        serde_json::to_string(&self.recent).unwrap_or_default()
    }

    pub fn on(&mut self, typed: String, found: Vec<String>) {
        if typed == self.asked {
            self.found = (typed, found);
        }
    }

    pub fn searched(&mut self, q: &str) {
        self.recent.retain(|r| !r.eq_ignore_ascii_case(q));
        self.recent.insert(0, q.to_owned());
        self.recent.truncate(KEPT);
        self.at = None;
    }

    /// What to list for `typed`: the searches that begin so, then YouTube's.
    fn lines(&self, typed: &str) -> Vec<Line> {
        let t = typed.trim().to_lowercase();
        let most = if t.is_empty() { SHOWN } else { 3 };
        let mut out: Vec<Line> = self.recent.iter().filter(|r| r.to_lowercase().starts_with(&t) && r.to_lowercase() != t).take(most).map(|r| Line { text: r.clone(), recent: true }).collect();
        // While the answer is on its way, the one for a letter less does.
        if !t.is_empty() && t.starts_with(&self.found.0.trim().to_lowercase()) && !self.found.0.is_empty() {
            for f in &self.found.1 {
                if out.len() < SHOWN && !out.iter().any(|l| l.text.eq_ignore_ascii_case(f)) {
                    out.push(Line { text: f.clone(), recent: false });
                }
            }
        }
        out
    }

    /// Up (`false`) or down through `n` lines, by way of none of them.
    fn step(&mut self, down: bool, n: usize) {
        self.at = match (self.at, down) {
            _ if n == 0 => None,
            (None, true) => Some(0),
            (None, false) => Some(n - 1),
            (Some(i), true) => (i + 1 < n).then_some(i + 1),
            (Some(i), false) => i.checked_sub(1),
        };
    }
}

/// Before the box takes its keys: the arrows go through the list, and Enter takes the line.
pub(super) fn keys(app: &mut App, ui: &Ui) {
    if !app.search_focused || !app.suggest.open {
        return;
    }
    let n = app.suggest.lines(&app.search_text).len();
    for (key, down) in [(Key::ArrowDown, true), (Key::ArrowUp, false)] {
        if ui.input_mut(|i| i.consume_key(Modifiers::NONE, key)) {
            app.suggest.step(down, n);
        }
    }
    if let Some(i) = app.suggest.at
        && ui.input(|i| i.key_pressed(Key::Enter))
        && let Some(line) = app.suggest.lines(&app.search_text).get(i)
    {
        app.search_text.clone_from(&line.text);
    }
}

/// The list under the box at `under`, and asking for it.
pub(super) fn list(app: &mut App, ui: &Ui, under: Rect) {
    let now = super::clock();
    if app.suggest.typed.0 != app.search_text {
        app.suggest.typed = (app.search_text.clone(), now);
        app.suggest.at = None;
    }
    let typed = app.search_text.trim().to_owned();
    if app.search_focused && !typed.is_empty() && typed != app.suggest.asked && crate::link::parse(&typed).is_none() {
        let left = REST - (now - app.suggest.typed.1);
        if left <= 0.0 {
            app.suggest.asked.clone_from(&typed);
            app.backend.request(crate::backend::Req::Suggest { typed });
        } else {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(left + 0.01));
        }
    }
    // A press on a line takes the focus first: the list stays for the click.
    let lines = app.suggest.lines(&app.search_text);
    app.suggest.open = !lines.is_empty() && (app.search_focused || app.suggest.open && app.suggest.over);
    if !app.suggest.open {
        app.suggest.over = false;
        return;
    }
    let (mut pick, mut drop) = (None, None);
    let size = vec2(under.width(), ROW * lines.len() as f32 + 12.0);
    let rect = Rect::from_min_size(pos2(under.left(), under.bottom() + 6.0), size);
    egui::Area::new(egui::Id::unique("search-suggestions")).order(egui::Order::Foreground).fixed_pos(rect.min).constrain(false).show(ui.ctx(), |ui| {
        ui.allocate_exact_size(size, Sense::hover());
        widgets::menu_panel(ui, rect, theme::corner(14.0), 1.0);
        for (i, l) in lines.iter().enumerate() {
            let r = Rect::from_min_size(rect.min + vec2(6.0, 6.0 + ROW * i as f32), vec2(rect.width() - 12.0, ROW));
            let resp = named(ui.interact(r, ui.scope_id().with(("line", i)), Sense::click()), &l.text).on_hover_cursor(egui::CursorIcon::PointingHand);
            if resp.hovered() || app.suggest.at == Some(i) {
                ui.painter().rect_filled(r, theme::menu_item_radius(), theme::glass(0.10));
            }
            widgets::icon_at(ui, pos2(r.left() + 16.0, r.center().y), if l.recent { icon::HISTORY } else { icon::SEARCH }, 15.0, theme::text_dim());
            widgets::text_at(ui, pos2(r.left() + 36.0, r.center().y - 9.0), &l.text, theme::regular(14.5), theme::text(), r.width() - 76.0);
            if l.recent {
                let x = Rect::from_center_size(pos2(r.right() - 18.0, r.center().y), Vec2::splat(26.0));
                let gone = named(ui.interact(x, ui.scope_id().with(("gone", i)), Sense::click()), crate::tr!("search-forget")).on_hover_text(crate::tr!("search-forget"));
                widgets::icon_at(ui, x.center(), icon::X, 14.0, if gone.hovered() { theme::text() } else { theme::text_dim() });
                if gone.clicked() {
                    drop = Some(l.text.clone());
                }
            }
            if resp.clicked() {
                pick = Some(l.text.clone());
            }
        }
    });
    app.suggest.over = ui.input(|i| i.pointer.latest_pos()).is_some_and(|p| rect.expand(6.0).contains(p));
    if let Some(gone) = drop {
        app.suggest.recent.retain(|r| *r != gone);
    } else if let Some(q) = pick {
        app.suggest.open = false;
        app.suggest.over = false;
        app.search_text.clone_from(&q);
        app.actions.push(Action::Go(Page::Search(q, Default::default())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searches_made_before_come_first_and_once() {
        let mut s = Suggest::default();
        for q in ["blender", "cats", "Blender"] {
            s.searched(q);
        }
        assert_eq!(s.recent, ["Blender", "cats"]);
        assert_eq!(s.lines("").len(), 2);
        s.asked = "bl".into();
        s.on("b".into(), vec!["late".into()]);
        s.on("bl".into(), vec!["blender".into(), "blue".into()]);
        let said = |t: &str| s.lines(t).into_iter().map(|l| (l.text, l.recent)).collect::<Vec<_>>();
        assert_eq!(said("bl"), [("Blender".to_owned(), true), ("blue".to_owned(), false)]);
        assert!(said("x").is_empty(), "not what's for another word");
        assert_eq!(Suggest::load(Some(s.saved())).recent, s.recent);
    }

    #[test]
    fn the_arrows_go_round_by_way_of_the_box() {
        let mut s = Suggest::default();
        let seen: Vec<_> = (0..3).map(|_| { s.step(true, 2); s.at }).collect();
        assert_eq!(seen, [Some(0), Some(1), None]);
        s.step(false, 2);
        assert_eq!(s.at, Some(1));
        s.step(true, 0);
        assert_eq!(s.at, None);
    }
}

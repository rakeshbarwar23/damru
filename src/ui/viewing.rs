//! Tells YouTube what's watched here, as its own page does: that a video was started, how much
//! of it was seen, and where it was left. So it's in the account's history, and goes on from
//! there on a phone or a TV.

use super::App;
use crate::account::Viewing;
use crate::backend::{AskAccount, Req, SaidAccount};

/// One opened and left at once wasn't watched, seconds.
const WORTH: f64 = 3.0;
/// How often YouTube's told how far it is, seconds: more often at first.
const OFTEN: f64 = 10.0;
const LATER: f64 = 40.0;

/// The video being watched, as YouTube is told of it.
pub(super) struct Watched {
    /// The number of the request it's from (`App::asks`).
    ask: u64,
    asked: bool,
    told: Option<Viewing>,
    /// What's been seen since the last word: from here, to here.
    from: f32,
    at: f32,
    began: f64,
    next: f64,
    playing: bool,
}

impl Watched {
    fn new(ask: u64, at: f32, now: f64) -> Self {
        Self { ask, asked: false, told: None, from: at, at, began: now, next: now + OFTEN, playing: true }
    }

    /// A frame on, at `at`: a stretch to tell of, if there's one.
    fn step(&mut self, at: f32, playing: bool, speed: f32, now: f64) -> Option<[f32; 3]> {
        // Moved by hand, what was seen ended where it was.
        let jumped = at < self.at - 0.5 || at - self.at > 4.0 * speed.max(1.0);
        let stopped = self.playing && !playing;
        if !jumped {
            self.at = at;
        }
        let due = jumped || stopped || playing && now >= self.next;
        let said = if due && self.told.is_some() { self.stretch(now) } else { None };
        if said.is_some() {
            self.next = now + if now - self.began < 3.0 * OFTEN { OFTEN } else { LATER };
        }
        if jumped {
            (self.from, self.at) = (at, at);
        }
        self.playing = playing;
        said
    }

    /// What's been seen since the last word.
    fn stretch(&mut self, now: f64) -> Option<[f32; 3]> {
        let from = std::mem::replace(&mut self.from, self.at);
        (self.at - from > 0.2).then_some([from, self.at, (now - self.began) as f32])
    }
}

impl App {
    fn tells(&self) -> bool {
        self.account.on() && self.account.tell
    }

    /// Once a frame, seen or not.
    pub(super) fn tell_viewing(&mut self) {
        if !self.tells() {
            self.watched = None;
            return;
        }
        if !self.player.loaded() || self.asked.is_some() {
            return;
        }
        let (now, at, playing) = (super::clock(), self.player.position().as_secs_f32(), self.playing());
        if self.watched.as_ref().is_none_or(|w| w.ask != self.asks) {
            if !playing {
                return;
            }
            self.watched = Some(Watched::new(self.asks, at, now));
        }
        let speed = self.player.speed();
        let id = self.current_id().map(str::to_owned);
        let Some(w) = &mut self.watched else { return };
        if playing && !w.asked && now - w.began >= WORTH && let Some(id) = id {
            w.asked = true;
            self.backend.request(Req::Account(AskAccount::Watch { id, ask: w.ask }));
        }
        if let Some(at) = w.step(at, playing, speed, now)
            && let Some(viewing) = w.told.clone()
        {
            self.backend.request(Req::Account(AskAccount::Seen { viewing, at, last: false }));
        }
    }

    pub(super) fn on_watching(&mut self, ask: u64, viewing: Viewing) {
        if let Some(w) = self.watched.as_mut().filter(|w| w.ask == ask) {
            w.told = Some(viewing);
        }
        // It lists this one now.
        self.drop_list(&super::Page::Shelf(crate::account::Shelf::History));
    }

    /// The video gives way to another, or the app closes: the last word on it.
    pub(super) fn viewing_over(&mut self) -> Option<AskAccount> {
        let mut w = self.watched.take()?;
        let viewing = w.told.take()?;
        let now = super::clock();
        let at = w.stretch(now).unwrap_or([w.at, w.at, (now - w.began) as f32]);
        Some(AskAccount::Seen { viewing, at, last: true })
    }

    /// What YouTube says of the video that plays is so here too.
    pub(super) fn match_youtube(&mut self) {
        let (Some(Ok(d)), Some(v)) = (&self.details, &self.video) else { return };
        self.library.match_video(v, d.liked, &d.channel, d.subscribed);
    }

    pub(super) fn on_playlists(&mut self, said: SaidAccount) {
        use crate::account::Edit;
        use super::Page;
        match said {
            SaidAccount::Playlists(found) => {
                self.account.lists_asked = false;
                // Asked again and failed, the ones there were stay.
                if found.is_ok() || self.account.lists.as_ref().is_none_or(Result::is_err) {
                    self.account.lists = Some(found);
                }
            }
            SaidAccount::PlaylistsFor(id, found) => {
                if let Some((which, lists)) = &mut self.account.saving
                    && *which == id
                {
                    *lists = Some(found);
                }
            }
            SaidAccount::Edited(edit, new) => {
                match edit {
                    Edit::New { name, videos } => {
                        let Some(id) = new else { return };
                        if let Some(Ok(lists)) = &mut self.account.lists {
                            lists.insert(0, crate::account::Playlist { id: id.clone(), name: name.clone(), picture: videos.first().map(|v| crate::browse::thumbs(v)[0].url.clone()), ..Default::default() });
                        }
                        self.toast(crate::tr!("playlist-made", name = name));
                        // Made to be looked at, or from under a video, to put it in.
                        if videos.is_empty() {
                            self.actions.push(super::Action::Go(Page::Online(id)));
                        }
                        self.account.saving = None;
                    }
                    Edit::Rename { id, name } => {
                        if let Some(p) = self.account.list_mut(&id) {
                            p.name = name;
                        }
                    }
                    Edit::Delete { id } => {
                        if let Some(Ok(lists)) = &mut self.account.lists {
                            lists.retain(|p| p.id != id);
                        }
                        let page = Page::Online(id);
                        if self.page == page {
                            self.page = Page::Playlists;
                        }
                        self.back.retain(|s| s.page != page);
                        self.forward.retain(|s| s.page != page);
                    }
                    Edit::Put { id, .. } => {
                        // Not under the pointer of who's taking several out.
                        let page = super::account::list_page(&id);
                        if self.page != page {
                            self.drop_list(&page);
                        }
                        self.account.lists_old = true;
                    }
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told() -> Watched {
        // Its address is YouTube's to say; here it's only that there is one.
        Watched { told: Some(Viewing::made_up()), ..Watched::new(1, 10.0, 100.0) }
    }

    #[test]
    fn youtube_is_told_now_and_then_of_what_was_seen_since() {
        let mut w = told();
        let mut said = Vec::new();
        for i in 1..=120 {
            said.extend(w.step(10.0 + i as f32, true, 1.0, 100.0 + f64::from(i)));
        }
        assert_eq!(said, [[10.0, 20.0, 10.0], [20.0, 30.0, 20.0], [30.0, 40.0, 30.0], [40.0, 80.0, 70.0], [80.0, 120.0, 110.0]]);
    }

    #[test]
    fn what_was_skipped_over_wasnt_seen() {
        let mut w = told();
        assert_eq!(w.step(12.0, true, 1.0, 102.0), None);
        assert_eq!(w.step(300.0, true, 1.0, 102.5), Some([10.0, 12.0, 2.5]));
        assert_eq!(w.step(302.0, false, 1.0, 104.0), Some([300.0, 302.0, 4.0]), "paused");
        assert_eq!(w.step(302.0, false, 1.0, 190.0), None, "nothing while it is");
        assert_eq!(w.step(20.0, true, 1.0, 191.0), None, "back to where it was: nothing new seen before it");
        assert_eq!(w.stretch(191.0), None);
    }

    #[test]
    fn nothing_is_said_before_youtube_has_answered() {
        let mut w = Watched { told: None, ..told() };
        assert_eq!(w.step(40.0, true, 40.0, 120.0), None);
        w.told = Some(Viewing::made_up());
        assert_eq!(w.step(41.0, true, 1.0, 121.0), Some([10.0, 41.0, 21.0]), "all of it since the start");
    }
}

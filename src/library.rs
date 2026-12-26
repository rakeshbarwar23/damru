//! What's kept on this Mac in place of a YouTube account: the channels followed, what was
//! watched, liked videos and playlists. All in `library.json` in the data folder, written
//! whole beside the old one and then put in its place, so it's never half there.

use std::path::{Path, PathBuf};

use crate::browse::Channel;
use crate::model::Video;

const FILE: &str = "library.json";
/// Raised when an older version would misread or lose something in the file.
const VERSION: u32 = 1;
/// How many videos the history goes back.
const SEEN_KEPT: usize = 2000;

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Follow {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub avatar: Option<String>,
    /// Subscribed to on YouTube, as far as is known: gone there, it goes here.
    #[serde(default)]
    pub there: bool,
}

impl Follow {
    /// As the lists of channels show it.
    pub fn channel(&self) -> Channel {
        Channel { id: self.id.clone(), name: self.name.clone(), avatar: self.avatar.clone(), ..Default::default() }
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Seen {
    pub video: Video,
    /// Seconds since 1970; 0 if it isn't known.
    pub at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Playlist {
    pub id: u64,
    pub name: String,
    pub videos: Vec<Video>,
}

/// The lists have the latest first, but for playlists' videos, which are in their order.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Library {
    version: u32,
    pub follows: Vec<Follow>,
    pub history: Vec<Seen>,
    pub likes: Vec<Video>,
    pub playlists: Vec<Playlist>,
    #[serde(skip)]
    changed: bool,
    /// There's a file that couldn't be read or moved: it's not written over.
    #[serde(skip)]
    locked: bool,
}

/// How reading the file went.
#[derive(Debug, PartialEq)]
pub enum Read {
    /// There wasn't one.
    New,
    Fine,
    /// It couldn't be read; its new name, if it could be put aside.
    Bad(Option<String>),
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// `v` for keeping: without what's only true today.
fn lasting(mut v: Video) -> Video {
    v.live = false;
    // Its views, but not "3 weeks ago" for ever.
    v.info = v.info.split(" · ").filter(|p| !p.ends_with("ago") && !p.contains("watching")).collect::<Vec<_>>().join(" · ");
    v.thumbs = crate::browse::thumbs(&v.id);
    v
}

/// The addresses of pictures come from the ids.
fn without_thumbs(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::Object(m) => {
            m.remove("thumbs");
            m.values_mut().for_each(without_thumbs);
        }
        serde_json::Value::Array(a) => a.iter_mut().for_each(without_thumbs),
        _ => {}
    }
}

/// `text` in place of what `path` has, all at once.
pub fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    let part = path.with_extension("part");
    std::fs::write(&part, text)?;
    std::fs::rename(&part, path)
}

impl Library {
    pub fn load(dir: &Path) -> (Self, Read) {
        let path = dir.join(FILE);
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return (Self::default(), Read::New),
            Err(e) => return Self::aside(&path, &e.to_string()),
        };
        match serde_json::from_str::<Self>(&text) {
            Ok(l) if l.version > VERSION => Self::aside(&path, "from a newer version"),
            Ok(mut l) => {
                let lists = l.history.iter_mut().map(|s| &mut s.video).chain(&mut l.likes).chain(l.playlists.iter_mut().flat_map(|p| &mut p.videos));
                lists.for_each(|v| v.thumbs = crate::browse::thumbs(&v.id));
                (l, Read::Fine)
            }
            Err(e) => Self::aside(&path, &e.to_string()),
        }
    }

    /// Starts afresh, keeping the file at `path` under another name.
    fn aside(path: &Path, why: &str) -> (Self, Read) {
        log::warn!("library: {why}");
        let name = format!("library-unread-{}.json", now());
        match std::fs::rename(path, path.with_file_name(&name)) {
            Ok(()) => (Self::default(), Read::Bad(Some(name))),
            Err(_) => (Self { locked: true, ..Default::default() }, Read::Bad(None)),
        }
    }

    /// Writes it if anything changed since. An error is told once, and tried again with the
    /// next change.
    pub fn save(&mut self, dir: &Path) -> std::io::Result<()> {
        if !std::mem::take(&mut self.changed) || self.locked {
            return Ok(());
        }
        self.version = VERSION;
        let mut all = serde_json::to_value(&*self)?;
        without_thumbs(&mut all);
        let path: PathBuf = dir.join(FILE);
        replace(&path, &all.to_string())
    }

    pub fn follows(&self, id: &str) -> bool {
        self.follows.iter().any(|f| f.id == id)
    }

    /// Follows `c`, or no longer: whether it's followed now.
    pub fn toggle_follow(&mut self, c: &Channel) -> bool {
        if c.id.is_empty() {
            return false;
        }
        self.changed = true;
        let had = self.follows.len();
        self.follows.retain(|f| f.id != c.id);
        let on = self.follows.len() == had;
        if on {
            self.follows.insert(0, Follow { id: c.id.clone(), name: c.name.clone(), avatar: c.avatar.clone(), there: false });
        }
        on
    }

    /// The account's subscriptions are `all`: those not here come after the ones that are, and
    /// those that were there and aren't any more go. What's only here stays. How many are new.
    pub fn match_subscriptions(&mut self, all: &[Channel]) -> usize {
        let had = self.follows.clone();
        self.follows.retain(|f| !f.there || all.iter().any(|c| c.id == f.id));
        let kept = self.follows.len();
        for c in all.iter().filter(|c| !c.id.is_empty()) {
            match self.follows.iter_mut().find(|f| f.id == c.id) {
                Some(f) => f.there = true,
                None => self.follows.push(Follow { id: c.id.clone(), name: c.name.clone(), avatar: c.avatar.clone(), there: true }),
            }
        }
        self.changed |= self.follows != had;
        self.follows.len() - kept
    }

    /// Whether `c` is subscribed to and `v` liked, as YouTube says.
    pub fn match_video(&mut self, v: &Video, liked: Option<bool>, c: &Channel, subscribed: Option<bool>) {
        if liked.is_some_and(|on| on != self.likes(&v.id)) {
            self.toggle_like(v);
        }
        if let Some(on) = subscribed.filter(|_| !c.id.is_empty()) {
            if on != self.follows(&c.id) {
                self.toggle_follow(c);
            }
            self.mark_there(&c.id);
        }
    }

    /// The channel `id` is subscribed to on YouTube too.
    pub fn mark_there(&mut self, id: &str) {
        if let Some(f) = self.follows.iter_mut().find(|f| f.id == id && !f.there) {
            f.there = true;
            self.changed = true;
        }
    }

    /// A followed channel's name and picture as they are now.
    pub fn update(&mut self, c: &Channel) {
        let Some(f) = self.follows.iter_mut().find(|f| f.id == c.id) else { return };
        if !c.name.is_empty() && f.name != c.name {
            f.name.clone_from(&c.name);
            self.changed = true;
        }
        if c.avatar.is_some() && f.avatar != c.avatar {
            f.avatar.clone_from(&c.avatar);
            self.changed = true;
        }
    }

    /// `v` is being watched: first in the history, once.
    pub fn saw(&mut self, v: Video, at: i64) {
        self.changed = true;
        self.history.retain(|s| s.video.id != v.id);
        self.history.insert(0, Seen { video: lasting(v), at });
        self.history.truncate(SEEN_KEPT);
    }

    pub fn forget(&mut self, id: &str) {
        self.changed = true;
        self.history.retain(|s| s.video.id != id);
    }

    pub fn clear_history(&mut self) {
        self.changed = true;
        self.history.clear();
    }

    pub fn likes(&self, id: &str) -> bool {
        self.likes.iter().any(|v| v.id == id)
    }

    pub fn toggle_like(&mut self, v: &Video) {
        self.changed = true;
        let had = self.likes.len();
        self.likes.retain(|l| l.id != v.id);
        if self.likes.len() == had {
            self.likes.insert(0, lasting(v.clone()));
        }
    }

    pub fn playlist(&self, id: u64) -> Option<&Playlist> {
        self.playlists.iter().find(|p| p.id == id)
    }

    fn playlist_mut(&mut self, id: u64) -> Option<&mut Playlist> {
        self.changed = true;
        self.playlists.iter_mut().find(|p| p.id == id)
    }

    /// A new playlist, empty: its id.
    pub fn new_playlist(&mut self, name: &str) -> u64 {
        self.changed = true;
        let id = self.playlists.iter().map(|p| p.id).max().unwrap_or(0) + 1;
        self.playlists.insert(0, Playlist { id, name: name.trim().to_owned(), videos: Vec::new() });
        id
    }

    pub fn rename_playlist(&mut self, id: u64, name: &str) {
        if let Some(p) = self.playlist_mut(id) {
            name.trim().clone_into(&mut p.name);
        }
    }

    pub fn delete_playlist(&mut self, id: u64) {
        self.changed = true;
        self.playlists.retain(|p| p.id != id);
    }

    /// Puts `v` at the end of a playlist, or takes it out.
    pub fn toggle_in(&mut self, id: u64, v: &Video) {
        let Some(p) = self.playlist_mut(id) else { return };
        let had = p.videos.len();
        p.videos.retain(|o| o.id != v.id);
        if p.videos.len() == had {
            p.videos.push(lasting(v.clone()));
        }
    }
}

/// Which day `at` was, seen from `now`: 0 today, 1 yesterday, by this Mac's own midnight.
pub fn days_ago(at: i64, now: i64) -> i64 {
    day(now) - day(at)
}

fn day(at: i64) -> i64 {
    (at + offset(at)).div_euclid(24 * 60 * 60)
}

/// Seconds this Mac's time zone was ahead of UTC at `at`.
#[cfg(unix)]
fn offset(at: i64) -> i64 {
    // SAFETY: both are valid for the call, which only writes `out`.
    unsafe {
        let mut out: libc::tm = std::mem::zeroed();
        let t = at as libc::time_t;
        if libc::localtime_r(&t, &mut out).is_null() { 0 } else { out.tm_gmtoff as i64 }
    }
}

#[cfg(windows)]
fn offset(at: i64) -> i64 {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime};
    let utc = (at + 11_644_473_600).max(0) * 10_000_000;
    let (mut there, mut here, mut out) = (SYSTEMTIME::default(), SYSTEMTIME::default(), FILETIME::default());
    // SAFETY: all are valid for the calls, which only write the last one of each.
    let done = unsafe {
        FileTimeToSystemTime(&FILETIME { dwLowDateTime: utc as u32, dwHighDateTime: (utc >> 32) as u32 }, &mut there)
            .and_then(|()| SystemTimeToTzSpecificLocalTime(None, &there, &mut here))
            .and_then(|()| SystemTimeToFileTime(&here, &mut out))
    };
    let local = i64::from(out.dwHighDateTime) << 32 | i64::from(out.dwLowDateTime);
    if done.is_ok() { (local - utc) / 10_000_000 } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(id: &str) -> Video {
        Video { id: id.into(), title: format!("T {id}"), info: "2M views · 3 weeks ago".into(), live: true, thumbs: crate::browse::thumbs(id), ..Default::default() }
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("flick-library-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn everything_comes_back_after_a_restart() {
        let dir = folder("back");
        let (mut l, how) = Library::load(&dir);
        assert_eq!(how, Read::New);
        assert!(l.toggle_follow(&Channel { id: "UCx".into(), name: "Blender".into(), ..Default::default() }));
        l.saw(video("a"), 100);
        l.saw(video("b"), 200);
        l.saw(video("a"), 300);
        l.toggle_like(&video("b"));
        let p = l.new_playlist("  Later ");
        l.toggle_in(p, &video("a"));
        l.toggle_in(p, &video("b"));
        l.save(&dir).unwrap();
        assert!(!std::fs::read_to_string(dir.join(FILE)).unwrap().contains("thumbs"));

        let (r, how) = Library::load(&dir);
        assert_eq!(how, Read::Fine);
        assert!(r.follows("UCx") && r.likes("b") && !r.likes("a"));
        assert_eq!(r.history.iter().map(|s| (s.video.id.as_str(), s.at)).collect::<Vec<_>>(), [("a", 300), ("b", 200)]);
        assert_eq!((r.playlist(p).unwrap().name.as_str(), r.playlist(p).unwrap().videos.len()), ("Later", 2));
        assert_eq!((r.history.clone(), r.likes.clone(), r.playlists.clone()), (l.history.clone(), l.likes.clone(), l.playlists.clone()));
        let kept = &r.likes[0];
        assert_eq!((kept.info.as_str(), kept.live, kept.thumbs.len()), ("2M views", false, 2));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_that_cant_be_read_is_kept_aside() {
        for (name, text) in [("damaged", "{\"follows\": [".to_owned()), ("newer", format!("{{\"version\": {}}}", VERSION + 1))] {
            let dir = folder(name);
            std::fs::write(dir.join(FILE), &text).unwrap();
            let (mut l, how) = Library::load(&dir);
            let Read::Bad(Some(aside)) = how else { panic!("{how:?}") };
            l.toggle_like(&video("a"));
            l.save(&dir).unwrap();
            assert_eq!(std::fs::read_to_string(dir.join(aside)).unwrap(), text);
            assert!(Library::load(&dir).0.likes("a"));
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    #[test]
    fn asking_again_undoes_it() {
        let mut l = Library::default();
        let c = Channel { id: "UCx".into(), ..Default::default() };
        assert!(l.toggle_follow(&c) && !l.toggle_follow(&c) && l.follows.is_empty());
        l.toggle_like(&video("a"));
        l.toggle_like(&video("a"));
        assert!(l.likes.is_empty());
        let (a, b) = (l.new_playlist("a"), l.new_playlist("b"));
        assert_ne!(a, b);
        l.toggle_in(a, &video("a"));
        l.toggle_in(a, &video("a"));
        assert!(l.playlist(a).unwrap().videos.is_empty());
        l.delete_playlist(a);
        assert!(l.playlist(a).is_none() && l.playlist(b).is_some());
    }

    #[test]
    fn subscriptions_come_after_what_was_followed_and_once() {
        let c = |id: &str| Channel { id: id.into(), ..Default::default() };
        let mut l = Library::default();
        let ids = |l: &Library| l.follows.iter().map(|f| f.id.clone()).collect::<Vec<_>>().join(" ");
        l.toggle_follow(&c("here"));
        l.toggle_follow(&c("a"));
        assert_eq!(l.match_subscriptions(&[c("b"), c("a"), c(""), c("d")]), 2);
        assert_eq!(ids(&l), "a here b d");
        // Unsubscribed from there, it goes; what was only ever here doesn't.
        assert_eq!((l.match_subscriptions(&[c("b")]), ids(&l)), (0, "here b".into()));
    }

    #[test]
    fn a_video_is_liked_and_subscribed_to_as_youtube_says() {
        let (c, v) = (Channel { id: "UCx".into(), ..Default::default() }, video("a"));
        let mut l = Library::default();
        l.match_video(&v, Some(true), &c, Some(true));
        assert!(l.likes("a") && l.follows("UCx") && l.follows[0].there);
        l.match_video(&v, None, &c, None);
        assert!(l.likes("a") && l.follows("UCx"), "nothing said, nothing changed");
        l.match_video(&v, Some(false), &c, Some(false));
        assert!(!l.likes("a") && !l.follows("UCx"));
    }

    #[test]
    fn the_history_lets_the_oldest_go() {
        let mut l = Library::default();
        for n in 0..SEEN_KEPT + 3 {
            l.saw(video(&n.to_string()), n as i64);
        }
        assert_eq!((l.history.len(), l.history[0].at), (SEEN_KEPT, SEEN_KEPT as i64 + 2));
    }

    #[test]
    fn days_go_by_midnight_here() {
        let at = 1_798_286_400;
        let noon = at - (at + offset(at)).rem_euclid(86400) + 43200;
        assert_eq!([0, 11 * 3600, 13 * 3600, 37 * 3600].map(|back| days_ago(noon - back, noon)), [0, 0, 1, 2]);
    }
}

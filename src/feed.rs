//! The new videos of the channels followed, for Home: each channel's own page, read together
//! and put in one order. Kept in `feed.json`, so Home has something at once the next time.

use std::collections::BTreeMap;
use std::path::Path;

use crate::library::Follow;
use crate::model::Video;

const FILE: &str = "feed.json";
/// How many of each channel's videos are kept, and how many Home shows.
const EACH: usize = 12;
const SHOWN: usize = 150;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
struct Fresh {
    video: Video,
    /// About when it came out, seconds since 1970.
    at: i64,
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct Feed {
    channels: BTreeMap<String, Vec<Fresh>>,
    /// When all of them were last asked for.
    pub at: i64,
}

/// How long ago YouTube says something was, seconds: "3 days ago" in "2M views · 3 days ago".
fn age(info: &str) -> Option<i64> {
    let said = info.split(" · ").find_map(|p| p.trim().strip_suffix("ago"))?;
    let start = said.find(|c: char| c.is_ascii_digit())?;
    let said = &said[start..];
    let digits = said.find(|c: char| !c.is_ascii_digit())?;
    let n: i64 = said[..digits].parse().ok()?;
    let unit = said[digits..].trim();
    let one = match unit {
        u if u.starts_with("mo") => 30 * 86400,
        u if u.starts_with('s') => 1,
        u if u.starts_with('m') => 60,
        u if u.starts_with('h') => 3600,
        u if u.starts_with('d') => 86400,
        u if u.starts_with('w') => 7 * 86400,
        u if u.starts_with('y') => 365 * 86400,
        _ => return None,
    };
    n.checked_mul(one)
}

/// Not out yet: there's nothing to play.
fn to_come(v: &Video) -> bool {
    ["Scheduled", "Premieres", "waiting", "Upcoming"].iter().any(|w| v.info.contains(w))
}

impl Feed {
    pub fn load(dir: &Path) -> Self {
        std::fs::read_to_string(dir.join(FILE)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self, dir: &Path) {
        if let Err(e) = serde_json::to_string(self).map_err(Into::into).and_then(|t| crate::library::replace(&dir.join(FILE), &t)) {
            log::warn!("feed: {e}");
        }
    }

    pub fn has(&self, id: &str) -> bool {
        self.channels.contains_key(id)
    }

    /// The channel `id`'s newest videos, as its page lists them now.
    pub fn take(&mut self, id: &str, videos: &[Video], now: i64) {
        let old = self.channels.remove(id).unwrap_or_default();
        // One with no age goes by the one before it, which is newer.
        let mut last = now;
        let fresh = videos.iter().filter(|v| !to_come(v)).take(EACH).map(|v| {
            let said = if v.live { Some(0) } else { age(&v.info) };
            // The first time it was seen, it was told more closely: "5 hours", not "1 day".
            let had = old.iter().find(|o| o.video.id == v.id && !o.video.live).map(|o| o.at);
            last = had.or(said.map(|a| now - a)).unwrap_or(last);
            Fresh { video: v.clone(), at: last }
        });
        let fresh = fresh.collect();
        self.channels.insert(id.to_owned(), fresh);
    }

    /// All of `follows`' videos, the newest first. Those of channels no longer followed go.
    pub fn merged(&mut self, follows: &[Follow]) -> Vec<Video> {
        self.channels.retain(|id, _| follows.iter().any(|f| f.id == *id));
        let mut all: Vec<(i64, usize, &Fresh)> = self.channels.values().flat_map(|c| c.iter().enumerate().map(|(i, f)| (-f.at, i, f))).collect();
        // Of the same age, each channel's first before any one's second.
        all.sort_by_key(|(at, i, _)| (*at, *i));
        all.into_iter().take(SHOWN).map(|(.., f)| f.video.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video(id: &str, info: &str) -> Video {
        Video { id: id.into(), info: info.into(), ..Default::default() }
    }

    fn follow(id: &str) -> Follow {
        Follow { id: id.into(), ..Default::default() }
    }

    fn ids(videos: &[Video]) -> Vec<&str> {
        videos.iter().map(|v| v.id.as_str()).collect()
    }

    #[test]
    fn ages_are_read_as_youtube_writes_them() {
        for (said, secs) in [("2M views · 3 days ago", Some(3 * 86400)), ("Streamed 1 hour ago", Some(3600)), ("5 minutes ago", Some(300)), ("2 months ago", Some(60 * 86400)), ("1mo ago", Some(30 * 86400)), ("9 views · 4d ago", Some(4 * 86400)), ("1 year ago", Some(365 * 86400)), ("2M views", None), ("ago", None), ("", None)] {
            assert_eq!(age(said), secs, "{said}");
        }
    }

    #[test]
    fn the_newest_of_all_channels_come_first() {
        let mut f = Feed::default();
        let now = 1_000_000_000;
        f.take("a", &[video("soon", "3 waiting · Scheduled for 1/2/27"), video("a1", "1 hour ago"), video("a2", "2 days ago"), video("a3", "")], now);
        f.take("b", &[video("b1", "3 hours ago"), video("b2", "2 days ago")], now);
        f.take("gone", &[video("g", "1 minute ago")], now);
        let live = Video { live: true, ..video("c1", "12 watching") };
        f.take("c", &[live], now);
        let all = f.merged(&[follow("a"), follow("b"), follow("c")]);
        assert_eq!(ids(&all), ["c1", "a1", "b1", "a2", "b2", "a3"]);
        assert!(!f.has("gone"));
    }

    #[test]
    fn a_video_keeps_the_time_it_was_first_seen_with() {
        let mut f = Feed::default();
        f.take("a", &[video("a1", "20 hours ago")], 1_000_000);
        f.take("b", &[video("b1", "1 day ago")], 1_000_000);
        // Four and a half hours on, both are "1 day ago".
        f.take("a", &[video("a1", "1 day ago")], 1_016_000);
        assert_eq!(f.channels["a"][0].at, 1_000_000 - 20 * 3600);
        assert_eq!(ids(&f.merged(&[follow("a"), follow("b")])), ["a1", "b1"]);
    }
}

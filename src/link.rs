//! Links to YouTube videos, pasted into the app or given at launch.

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    /// A video; `start`: the seconds in it starts at.
    /// One of the upright, short ones.
    Short(String),
    Video { id: String, start: Option<u32> },
    /// A channel's page, by its id or its "@handle".
    Channel(String),
    Playlist(String),
}

/// A video's page on YouTube.
pub fn watch_url(id: &str) -> String {
    format!("https://www.youtube.com/watch?v={id}")
}

/// The first link in `text`.
pub fn parse(text: &str) -> Option<Link> {
    text.split_whitespace().find_map(parse_one)
}

/// The first link pasted among `events`.
pub fn pasted(events: &[egui::Event]) -> Option<Link> {
    events.iter().find_map(|e| if let egui::Event::Paste(text) = e { parse(text) } else { None })
}

fn parse_one(word: &str) -> Option<Link> {
    let word = word.trim_matches(['<', '>', '(', ')', '"', '\'', ',', '.', '!', ';']);
    let rest = match word.split_once("://") {
        Some((scheme, rest)) => (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")).then_some(rest)?,
        None => word,
    };
    let rest = rest.split('#').next()?;
    let (address, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (host, path) = address.split_once('/')?;
    let host = host.to_ascii_lowercase();
    let host = host.strip_prefix("www.").or(host.strip_prefix("m.")).unwrap_or(&host);
    let mut path = path.split('/');
    let (first, second) = (path.next()?, path.next().unwrap_or(""));
    let param = |name: &str| query.split('&').find_map(|p| p.strip_prefix(name)?.strip_prefix('='));
    let start = param("t").or(param("start")).and_then(seconds);
    match (host, first) {
        ("youtu.be", id) => video(id, start),
        ("youtube.com" | "music.youtube.com", "watch") => video(param("v")?, start),
        ("youtube.com" | "music.youtube.com" | "youtube-nocookie.com", "live" | "embed") => video(second, start),
        ("youtube.com" | "music.youtube.com", "playlist") => param("list").filter(|l| l.len() > 2 && is_id(l)).map(|l| Link::Playlist(l.to_owned())),
        ("youtube.com", "shorts") => (second.len() == 11 && is_id(second)).then(|| Link::Short(second.to_owned())),
        ("youtube.com", "channel") => (second.starts_with("UC") && is_id(second)).then(|| Link::Channel(second.to_owned())),
        ("youtube.com", at) if at.len() > 1 && at.strip_prefix('@').is_some_and(|h| h.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.%".contains(&b))) => Some(Link::Channel(at.to_owned())),
        _ => None,
    }
}

/// A link's start time, as YouTube writes it: `90`, `90s`, `1m30s`, `1h2m3s`.
fn seconds(t: &str) -> Option<u32> {
    let (mut rest, mut total) = (t, 0u32);
    for (unit, scale) in [('h', 3600), ('m', 60), ('s', 1)] {
        if let Some((n, after)) = rest.split_once(unit) {
            total = total.checked_add(n.parse::<u32>().ok()?.checked_mul(scale)?)?;
            rest = after;
        }
    }
    if !rest.is_empty() {
        total = total.checked_add(rest.parse().ok()?)?;
    }
    (total > 0).then_some(total)
}

fn video(id: &str, start: Option<u32>) -> Option<Link> {
    (id.len() == 11 && is_id(id)).then(|| Link::Video { id: id.to_owned(), start })
}

fn is_id(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn videos_from_the_ways_youtube_links_them() {
        for url in [
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
            "https://www.youtube.com/watch?si=abc&v=aqz-KE-bpKQ&feature=share#x",
            "http://youtube.com/watch?v=aqz-KE-bpKQ&t=",
            "HTTPS://M.YouTube.com/watch?v=aqz-KE-bpKQ&list=PLabc",
            "youtu.be/aqz-KE-bpKQ?si=abc",
            "https://youtube.com/live/aqz-KE-bpKQ?feature=share",
            "  <https://youtu.be/aqz-KE-bpKQ>\n",
            "watch this: https://youtu.be/aqz-KE-bpKQ, it's good",
        ] {
            assert_eq!(parse(url), Some(Link::Video { id: "aqz-KE-bpKQ".into(), start: None }), "{url}");
        }
    }

    #[test]
    fn a_video_starts_where_its_link_says() {
        let at = |q: &str| match parse(&format!("https://youtu.be/aqz-KE-bpKQ?{q}")) {
            Some(Link::Video { start, .. }) => start,
            other => panic!("{q}: {other:?}"),
        };
        assert_eq!(at("t=90"), Some(90));
        assert_eq!(at("si=abc&t=1m30s"), Some(90));
        assert_eq!(at("t=1h2m3s"), Some(3723));
        assert_eq!(at("t=0"), None);
        assert_eq!(at("t=soon"), None);
    }

    #[test]
    fn channels_by_id_and_handle() {
        let channel = |c: &str| Some(Link::Channel(c.into()));
        assert_eq!(parse("https://www.youtube.com/channel/UCSMOQeBJ2RAnuFungnQOxLg/videos"), channel("UCSMOQeBJ2RAnuFungnQOxLg"));
        assert_eq!(parse("https://youtube.com/@Blender?si=x"), channel("@Blender"));
        assert_eq!(parse("https://youtube.com/@"), None);
    }

    #[test]
    fn other_text_is_no_link() {
        for text in ["", "big buck bunny", "https://example.com/watch?v=aqz-KE-bpKQ", "https://youtube.com.evil.example/watch?v=aqz-KE-bpKQ", "https://youtu.be/short", "https://www.youtube.com/feed/history"] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn a_shorts_link_is_told_apart() {
        for url in ["https://www.youtube.com/shorts/aqz-KE-bpKQ", "youtube.com/shorts/aqz-KE-bpKQ?feature=share"] {
            assert_eq!(parse(url), Some(Link::Short("aqz-KE-bpKQ".into())), "{url}");
        }
        assert_eq!(parse("https://www.youtube.com/shorts/"), None);
    }
}

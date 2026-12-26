//! What YouTube's own site shows: search, channel pages, and a video's details with what's
//! related to it, asked of the same web API the site uses, with no account.
//!
//! The reading of its answers follows Linen's (crates/core/src/yt.rs, GPL-3.0-or-later).
//! YouTube changes them now and then, so shapes that aren't known are skipped rather than
//! failing the whole page. Shorts are left out.

use std::collections::HashSet;

use serde_json::{Value, json};

use crate::model::{Thumb, Video};
use crate::yt::post;

/// The "Videos" tab of a channel's page.
const TAB_VIDEOS: &str = "EgZ2aWRlb3PyBgQKAjoA";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Channel {
    pub id: String,
    pub name: String,
    pub avatar: Option<String>,
    pub banner: Option<String>,
    /// As YouTube puts it: "@Blender · 1.26M subscribers · 1.5K videos".
    pub meta: String,
    pub about: String,
}

/// Some of a list; `more` asks for the next part.
#[derive(Clone, Debug, Default)]
pub struct Listing {
    pub videos: Vec<Video>,
    pub channels: Vec<Channel>,
    pub more: Option<String>,
    /// On a channel's own page, whose it is.
    pub channel: Option<Channel>,
}

/// Where a link in a description goes.
#[derive(Clone, Debug, PartialEq)]
pub enum Goes {
    /// A moment in this video, seconds.
    Time(f32),
    Video(String),
    Channel(String),
    Web(String),
}

/// A piece of a description, and where it goes if it's a link.
pub type Piece = (String, Option<Goes>);

#[derive(Clone, Debug, Default)]
pub struct Details {
    pub title: String,
    pub channel: Channel,
    /// "3,012,345 views", "74K" likes, "Nov 10, 2014".
    pub views: String,
    pub likes: String,
    pub date: String,
    pub description: Vec<Piece>,
    /// Where each chapter starts, seconds, and what it's called.
    pub chapters: Vec<(f32, String)>,
    pub related: Vec<Video>,
    pub comments: crate::comments::Start,
    /// Whether the one signed in likes it, and subscribes to its channel; asked with no account,
    /// it isn't said.
    pub liked: Option<bool>,
    pub subscribed: Option<bool>,
}

pub fn body(mut ask: Value) -> Value {
    ask["context"] = json!({"client": {"clientName": "WEB", "clientVersion": crate::yt::WEB_VERSION, "hl": "en", "gl": "US"}});
    ask
}

pub async fn search(http: &reqwest::Client, query: &str, more: Option<&str>) -> anyhow::Result<Listing> {
    let ask = more.map_or_else(|| json!({"query": query}), |c| json!({"continuation": c}));
    Ok(listing(&post(http, "search", &body(ask)).await?, None))
}

/// A channel's videos, the newest first. `key`: its id, or its "@handle".
pub async fn channel(http: &reqwest::Client, key: &str, more: Option<&str>, known: Option<&Channel>) -> anyhow::Result<Listing> {
    if let Some(c) = more {
        return Ok(listing(&post(http, "browse", &body(json!({"continuation": c}))).await?, known));
    }
    let id = if key.starts_with('@') {
        let found = post(http, "navigation/resolve_url", &body(json!({"url": format!("https://www.youtube.com/{key}")}))).await?;
        found["endpoint"]["browseEndpoint"]["browseId"].as_str().filter(|id| id.starts_with("UC")).ok_or_else(|| anyhow::anyhow!("{}", crate::tr!("channel-not-found")))?.to_owned()
    } else {
        key.to_owned()
    };
    let answer = post(http, "browse", &body(json!({"browseId": id, "params": TAB_VIDEOS}))).await?;
    let whose = channel_info(&answer, &id);
    let mut found = listing(&answer, Some(&whose));
    found.channel = Some(whose);
    Ok(found)
}

pub async fn details(http: &reqwest::Client, id: &str) -> anyhow::Result<Details> {
    Ok(read_details(&post(http, "next", &body(json!({"videoId": id}))).await?, id))
}

/// Every value under `key`, anywhere in `v`.
pub fn find<'a>(v: &'a Value, key: &str) -> Vec<&'a Value> {
    fn walk<'a>(v: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
        match v {
            Value::Object(m) => {
                for (k, v) in m {
                    if k == key {
                        out.push(v);
                    }
                    walk(v, key, out);
                }
            }
            Value::Array(a) => a.iter().for_each(|v| walk(v, key, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(v, key, &mut out);
    out
}

/// Text in any of the shapes YouTube writes it.
pub fn text(v: &Value) -> String {
    if let Some(runs) = v["runs"].as_array() {
        return runs.iter().filter_map(|r| r["text"].as_str()).collect();
    }
    let plain = v["simpleText"].as_str().or(v["content"].as_str()).or(v["dynamicTextViewModel"]["text"]["content"].as_str()).or(v.as_str());
    plain.unwrap_or_default().to_owned()
}

/// The largest picture listed.
pub fn image(v: &Value) -> Option<String> {
    let list = v["thumbnails"].as_array().or(v["sources"].as_array())?;
    let url = list.iter().max_by_key(|t| t["width"].as_u64().unwrap_or(0))?["url"].as_str()?;
    let url = if url.starts_with("//") { format!("https:{url}") } else { url.to_owned() };
    url.starts_with("https://").then_some(url)
}

/// `4:19:10` in seconds.
fn seconds(s: &str) -> Option<u32> {
    let s = s.trim();
    if !s.contains(':') {
        return None;
    }
    s.split(':').try_fold(0u32, |sum, part| sum.checked_mul(60)?.checked_add(part.trim().parse().ok()?))
}

/// A video's pictures, by its id: the addresses in the answers run out, these don't.
pub fn thumbs(id: &str) -> Vec<Thumb> {
    [("mqdefault", 320, 180), ("hqdefault", 480, 360)].map(|(name, width, height)| Thumb { url: format!("{}/vi/{id}/{name}.jpg", crate::yt::host("https://i.ytimg.com")), width, height }).into()
}

pub fn listing(answer: &Value, whose: Option<&Channel>) -> Listing {
    let mut out = Listing::default();
    collect(answer, &mut out, &mut HashSet::new(), whose);
    // The marker at the end of the list; other tokens are for filters and the like.
    out.more = find(answer, "continuationItemRenderer").iter().filter_map(|c| find(c, "continuationCommand").iter().find_map(|c| c["token"].as_str())).next_back().map(str::to_owned);
    out
}

fn collect(v: &Value, out: &mut Listing, seen: &mut HashSet<String>, whose: Option<&Channel>) {
    let m = match v {
        Value::Array(a) => return a.iter().for_each(|v| collect(v, out, seen, whose)),
        Value::Object(m) => m,
        _ => return,
    };
    for (k, v) in m {
        match k.as_str() {
            // Shorts.
            "reelShelfRenderer" | "shortsLockupViewModel" | "reelItemRenderer" | "gridShelfViewModel" => {}
            // Advertisements.
            "adSlotRenderer" | "promotedVideoRenderer" | "promotedSparklesWebRenderer" => {}
            "videoRenderer" | "compactVideoRenderer" | "gridVideoRenderer" | "playlistVideoRenderer" => {
                out.videos.extend(video(v, whose).filter(|h| !is_short(v) && seen.insert(h.id.clone())));
            }
            "lockupViewModel" => {
                if v["contentType"] == "LOCKUP_CONTENT_TYPE_VIDEO" {
                    out.videos.extend(lockup(v, whose).filter(|h| !is_short(v) && seen.insert(h.id.clone())));
                }
            }
            "channelRenderer" => {
                let id = v["channelId"].as_str().unwrap_or_default().to_owned();
                if !id.is_empty() && seen.insert(id.clone()) {
                    // The handle is in "subscriberCountText", and the count in "videoCountText".
                    let meta: Vec<_> = [text(&v["subscriberCountText"]), text(&v["videoCountText"])].into_iter().filter(|s| !s.is_empty()).collect();
                    out.channels.push(Channel { id, name: text(&v["title"]), avatar: image(&v["thumbnail"]), meta: meta.join(" · "), about: text(&v["descriptionSnippet"]), ..Default::default() });
                }
            }
            _ => collect(v, out, seen, whose),
        }
    }
}

/// One listed among the videos that opens as a Short.
fn is_short(v: &Value) -> bool {
    !find(v, "reelWatchEndpoint").is_empty() || find(v, "webCommandMetadata").iter().any(|c| c["url"].as_str().is_some_and(|u| u.starts_with("/shorts/")))
}

fn info(parts: impl IntoIterator<Item = String>) -> String {
    parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// The older cards.
fn video(v: &Value, whose: Option<&Channel>) -> Option<Video> {
    let id = v["videoId"].as_str().filter(|id| !id.is_empty())?.to_owned();
    let by = if v["longBylineText"].is_object() { &v["longBylineText"] } else { &v["shortBylineText"] };
    let channel_id = by["runs"][0]["navigationEndpoint"]["browseEndpoint"]["browseId"].as_str().map(str::to_owned);
    let views = Some(text(&v["shortViewCountText"])).filter(|s| !s.is_empty()).unwrap_or_else(|| text(&v["viewCountText"]));
    // A playlist's card says both in one: "2M views • 3 years ago".
    let views = if views.is_empty() { text(&v["videoInfo"]).replace(" • ", " · ") } else { views };
    let duration = seconds(&text(&v["lengthText"]));
    Some(Video {
        title: text(&v["title"]),
        channel: Some(text(by)).filter(|s| !s.is_empty()).or(whose.map(|c| c.name.clone())).unwrap_or_default(),
        channel_id: channel_id.or(whose.map(|c| c.id.clone())),
        live: duration.is_none() && (views.contains("watching") || v["badges"].to_string().contains("LIVE")),
        duration,
        info: info([views, text(&v["publishedTimeText"])]),
        thumbs: thumbs(&id),
        id,
    })
}

/// The newer cards.
fn lockup(v: &Value, whose: Option<&Channel>) -> Option<Video> {
    let id = v["contentId"].as_str().filter(|id| !id.is_empty())?.to_owned();
    let meta = &v["metadata"]["lockupMetadataViewModel"];
    let mut h = Video { title: text(&meta["title"]), thumbs: thumbs(&id), id, ..Default::default() };
    // The channel, from its picture's link: a channel's own page has none.
    h.channel_id = find(&meta["image"], "browseId").iter().find_map(|b| b.as_str()).map(str::to_owned);
    if let Some(c) = whose {
        h.channel = c.name.clone();
        h.channel_id.get_or_insert_with(|| c.id.clone());
    }
    let mut said = Vec::new();
    for row in meta["metadata"]["contentMetadataViewModel"]["metadataRows"].as_array().into_iter().flatten() {
        for part in row["metadataParts"].as_array().into_iter().flatten().map(|p| text(&p["text"])).filter(|p| !p.is_empty()) {
            h.live |= part.contains("watching");
            if h.channel.is_empty() {
                h.channel = part;
            } else if part != h.channel {
                said.push(part);
            }
        }
    }
    for badge in find(&v["contentImage"], "thumbnailBadgeViewModel") {
        let t = badge["text"].as_str().unwrap_or_default();
        h.duration = h.duration.or(seconds(t));
        h.live |= t == "LIVE";
    }
    h.info = info(said);
    Some(h)
}

fn channel_info(answer: &Value, id: &str) -> Channel {
    let mut c = Channel { id: id.to_owned(), ..Default::default() };
    if let Some(h) = find(answer, "pageHeaderViewModel").first() {
        c.name = text(&h["title"]);
        c.avatar = find(&h["image"], "image").iter().find_map(|i| image(i));
        c.banner = find(&h["banner"], "image").iter().find_map(|i| image(i));
        let rows = h["metadata"]["contentMetadataViewModel"]["metadataRows"].as_array().into_iter().flatten();
        c.meta = info(rows.flat_map(|r| r["metadataParts"].as_array().into_iter().flatten()).map(|p| text(&p["text"])));
        c.about = text(&h["description"]["descriptionPreviewViewModel"]["description"]);
    }
    if let Some(m) = find(answer, "channelMetadataRenderer").first() {
        if c.name.is_empty() {
            c.name = text(&m["title"]);
        }
        if c.about.is_empty() {
            c.about = text(&m["description"]);
        }
        c.avatar = c.avatar.or_else(|| image(&m["avatar"]));
    }
    c
}

pub fn read_details(answer: &Value, id: &str) -> Details {
    let mut out = Details { comments: crate::comments::start(answer), ..Default::default() };
    if let Some(p) = find(answer, "videoPrimaryInfoRenderer").first() {
        out.title = text(&p["title"]);
        out.views = text(&p["viewCount"]["videoViewCountRenderer"]["viewCount"]);
        out.date = text(&p["dateText"]);
        // The like button's label: the first short number on it.
        let like = find(&p["videoActions"], "likeButtonViewModel");
        let titles = like.first().map(|l| find(l, "title")).unwrap_or_default();
        out.likes = titles.iter().filter_map(|t| t.as_str()).find(|s| s.starts_with(|c: char| c.is_ascii_digit())).unwrap_or_default().to_owned();
    }
    let signed_in = find(&answer["responseContext"]["serviceTrackingParams"], "params").iter().filter_map(|p| p.as_array()).flatten().any(|p| p["key"] == "logged_in" && p["value"] == "1");
    if signed_in {
        out.liked = find(answer, "likeStatusEntity").iter().find_map(|l| l["likeStatus"].as_str()).map(|s| s == "LIKE");
        let button = find(answer, "subscribeButtonRenderer").iter().find_map(|b| b["subscribed"].as_bool());
        out.subscribed = button.or_else(|| find(answer, "subscriptionStateEntity").iter().find_map(|b| b["subscribed"].as_bool()));
    }
    if let Some(s) = find(answer, "videoSecondaryInfoRenderer").first() {
        let o = &s["owner"]["videoOwnerRenderer"];
        out.channel = Channel {
            id: o["navigationEndpoint"]["browseEndpoint"]["browseId"].as_str().unwrap_or_default().to_owned(),
            name: text(&o["title"]),
            avatar: image(&o["thumbnail"]),
            meta: text(&o["subscriberCountText"]),
            ..Default::default()
        };
        out.description = pieces(&s["attributedDescription"], id);
    }
    // Listed twice, for the panel and for the seek bar.
    for m in find(answer, "macroMarkersListItemRenderer") {
        let at = m["onTap"]["watchEndpoint"]["startTimeSeconds"].as_f64().map(|s| s as f32).or_else(|| seconds(&text(&m["timeDescription"])).map(|s| s as f32));
        if let Some(at) = at.filter(|at| !out.chapters.iter().any(|(had, _)| had == at)) {
            out.chapters.push((at, text(&m["title"])));
        }
    }
    out.chapters.sort_by(|a, b| a.0.total_cmp(&b.0));
    if let Some(side) = find(answer, "secondaryResults").first() {
        out.related = listing(side, None).videos;
        out.related.retain(|v| v.id != id);
    }
    out
}

/// A description cut at its links. Their places are counted in UTF-16 units, as in JavaScript.
pub fn pieces(desc: &Value, this_video: &str) -> Vec<Piece> {
    let all: Vec<u16> = desc["content"].as_str().unwrap_or_default().encode_utf16().collect();
    let mut links: Vec<(usize, usize, Goes)> = desc["commandRuns"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|run| {
            let start = usize::try_from(run["startIndex"].as_u64()?).ok()?;
            let end = start.checked_add(usize::try_from(run["length"].as_u64()?).ok()?)?;
            (start < end && end <= all.len()).then_some(())?;
            Some((start, end, goes(&run["onTap"]["innertubeCommand"], this_video)?))
        })
        .collect();
    links.sort_by_key(|l| l.0);
    let (mut out, mut at) = (Vec::new(), 0);
    for (start, end, to) in links {
        if start < at {
            continue;
        }
        if start > at {
            out.push((String::from_utf16_lossy(&all[at..start]), None));
        }
        out.push((String::from_utf16_lossy(&all[start..end]), Some(to)));
        at = end;
    }
    if at < all.len() {
        out.push((String::from_utf16_lossy(&all[at..]), None));
    }
    out
}

fn goes(cmd: &Value, this_video: &str) -> Option<Goes> {
    if let Some(w) = cmd.get("watchEndpoint") {
        let id = w["videoId"].as_str().unwrap_or(this_video);
        return Some(if id == this_video { Goes::Time(w["startTimeSeconds"].as_f64().unwrap_or(0.0) as f32) } else { Goes::Video(id.to_owned()) });
    }
    if let Some(u) = cmd["urlEndpoint"]["url"].as_str() {
        // Links out go through a page of YouTube's own: the real address is in it.
        let u = url::Url::parse(u).ok()?;
        let ours = u.host_str().is_some_and(|h| h == "youtube.com" || h.ends_with(".youtube.com"));
        let real = if ours && u.path() == "/redirect" { url::Url::parse(&u.query_pairs().find(|(k, _)| k == "q")?.1).ok()? } else { u };
        return matches!(real.scheme(), "http" | "https").then(|| Goes::Web(real.into()));
    }
    let id = cmd["browseEndpoint"]["browseId"].as_str()?;
    id.starts_with("UC").then(|| Goes::Channel(id.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_gives_videos_and_channels_without_shorts_or_ads() {
        let answer = json!({"contents": [
            {"adSlotRenderer": {"x": {"videoRenderer": {"videoId": "ad"}}}},
            {"channelRenderer": {"channelId": "UCx", "title": {"simpleText": "Blender"}, "subscriberCountText": {"simpleText": "@Blender"}, "videoCountText": {"simpleText": "1M subscribers"}, "thumbnail": {"thumbnails": [{"url": "//yt3.ggpht.com/a", "width": 88}]}}},
            {"videoRenderer": {"videoId": "one", "title": {"runs": [{"text": "Big "}, {"text": "Buck"}]}, "longBylineText": {"runs": [{"text": "Blender", "navigationEndpoint": {"browseEndpoint": {"browseId": "UCx"}}}]}, "lengthText": {"simpleText": "10:35"}, "shortViewCountText": {"simpleText": "2M views"}, "publishedTimeText": {"simpleText": "10 years ago"}}},
            {"videoRenderer": {"videoId": "one"}},
            {"videoRenderer": {"videoId": "short", "navigationEndpoint": {"reelWatchEndpoint": {}}}},
            {"reelShelfRenderer": {"items": [{"videoRenderer": {"videoId": "short2"}}]}},
            {"continuationItemRenderer": {"continuationEndpoint": {"continuationCommand": {"token": "next"}}}},
        ]});
        let l = listing(&answer, None);
        assert_eq!(l.videos.len(), 1);
        let v = &l.videos[0];
        assert_eq!((v.id.as_str(), v.title.as_str(), v.channel.as_str(), v.channel_id.as_deref()), ("one", "Big Buck", "Blender", Some("UCx")));
        assert_eq!((v.duration, v.info.as_str(), v.live), (Some(635), "2M views · 10 years ago", false));
        assert_eq!((l.channels[0].meta.as_str(), l.channels[0].avatar.as_deref()), ("@Blender · 1M subscribers", Some("https://yt3.ggpht.com/a")));
        assert_eq!(l.more.as_deref(), Some("next"));
    }

    fn card(rows: Value, badge: &str) -> Value {
        json!({"lockupViewModel": {"contentType": "LOCKUP_CONTENT_TYPE_VIDEO", "contentId": "two", "contentImage": {"thumbnailBadgeViewModel": {"text": badge}},
            "metadata": {"lockupMetadataViewModel": {"title": {"content": "Sintel"}, "metadata": {"contentMetadataViewModel": {"metadataRows": rows}}}}}})
    }

    #[test]
    fn the_newer_cards_read_with_and_without_a_channel() {
        let part = |s: &str| json!({"text": {"content": s}});
        let related = card(json!([{"metadataParts": [part("Blender")]}, {"metadataParts": [part("5M views"), part("1 year ago")]}]), "14:48");
        let v = &listing(&related, None).videos[0];
        assert_eq!((v.channel.as_str(), v.info.as_str(), v.duration), ("Blender", "5M views · 1 year ago", Some(888)));
        let own = card(json!([{"metadataParts": [part("5M views"), part("1 year ago")]}]), "14:48");
        let whose = Channel { id: "UCx".into(), name: "Blender".into(), ..Default::default() };
        let v = &listing(&own, Some(&whose)).videos[0];
        assert_eq!((v.channel.as_str(), v.channel_id.as_deref(), v.info.as_str()), ("Blender", Some("UCx"), "5M views · 1 year ago"));
        let live = card(json!([{"metadataParts": [part("Blender")]}, {"metadataParts": [part("12 watching")]}]), "LIVE");
        assert!(listing(&live, None).videos[0].live);
    }

    #[test]
    fn a_description_is_cut_at_its_links() {
        // The emoji is two UTF-16 units.
        let desc = json!({"content": "😀 0:30 start\nsite and more", "commandRuns": [
            {"startIndex": 14, "length": 4, "onTap": {"innertubeCommand": {"urlEndpoint": {"url": "https://www.youtube.com/redirect?event=x&q=https%3A%2F%2Fexample.com%2Fa%3Fb%3D1"}}}},
            {"startIndex": 3, "length": 4, "onTap": {"innertubeCommand": {"watchEndpoint": {"videoId": "me", "startTimeSeconds": 30}}}},
            {"startIndex": 900, "length": 4, "onTap": {"innertubeCommand": {"watchEndpoint": {"videoId": "me"}}}},
        ]});
        assert_eq!(pieces(&desc, "me"), vec![
            ("😀 ".to_owned(), None),
            ("0:30".to_owned(), Some(Goes::Time(30.0))),
            (" start\n".to_owned(), None),
            ("site".to_owned(), Some(Goes::Web("https://example.com/a?b=1".into()))),
            (" and more".to_owned(), None),
        ]);
    }

    #[test]
    fn only_web_addresses_are_opened() {
        for bad in ["file:///etc/passwd", "javascript:alert(1)", "https://www.youtube.com/redirect?q=file%3A%2F%2F%2Fetc"] {
            assert_eq!(goes(&json!({"urlEndpoint": {"url": bad}}), "me"), None, "{bad}");
        }
    }

    #[test]
    fn details_have_the_channel_and_what_is_related() {
        let answer = json!({"contents": {
            "a": {"videoPrimaryInfoRenderer": {"title": {"runs": [{"text": "T"}]}, "viewCount": {"videoViewCountRenderer": {"viewCount": {"simpleText": "3,012 views"}}}, "dateText": {"simpleText": "Nov 10, 2014"}, "videoActions": {"likeButtonViewModel": {"title": "74K"}}}},
            "b": {"videoSecondaryInfoRenderer": {"owner": {"videoOwnerRenderer": {"title": {"runs": [{"text": "Blender"}]}, "subscriberCountText": {"simpleText": "1M subscribers"}, "navigationEndpoint": {"browseEndpoint": {"browseId": "UCx"}}}}}},
            "c": [{"macroMarkersListItemRenderer": {"title": {"simpleText": "Two"}, "onTap": {"watchEndpoint": {"startTimeSeconds": 75}}}}, {"macroMarkersListItemRenderer": {"title": {"simpleText": "One"}, "timeDescription": {"simpleText": "0:00"}}}, {"macroMarkersListItemRenderer": {"title": {"simpleText": "Two"}, "onTap": {"watchEndpoint": {"startTimeSeconds": 75}}}}],
            "secondaryResults": {"results": [{"compactVideoRenderer": {"videoId": "me"}}, {"compactVideoRenderer": {"videoId": "other"}}]},
        }});
        let d = read_details(&answer, "me");
        assert_eq!((d.title.as_str(), d.views.as_str(), d.likes.as_str(), d.date.as_str()), ("T", "3,012 views", "74K", "Nov 10, 2014"));
        assert_eq!((d.channel.id.as_str(), d.channel.name.as_str(), d.channel.meta.as_str()), ("UCx", "Blender", "1M subscribers"));
        assert_eq!((d.liked, d.subscribed), (None, None), "nobody signed in");
        assert_eq!(d.chapters, [(0.0, "One".to_owned()), (75.0, "Two".to_owned())]);
        assert_eq!(d.related.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), ["other"]);
    }

    #[test]
    fn signed_in_a_video_says_whether_its_liked_and_subscribed_to() {
        let answer = |like: &str, sub: bool| json!({"responseContext": {"serviceTrackingParams": [{"params": [{"key": "logged_in", "value": "1"}]}]},
            "a": {"likeStatusEntity": {"likeStatus": like}}, "b": {"subscribeButtonRenderer": {"subscribed": sub}}});
        let d = read_details(&answer("LIKE", false), "me");
        assert_eq!((d.liked, d.subscribed), (Some(true), Some(false)));
        let d = read_details(&answer("INDIFFERENT", true), "me");
        assert_eq!((d.liked, d.subscribed), (Some(false), Some(true)));
    }

    #[test]
    fn an_unknown_answer_is_an_empty_page() {
        let l = listing(&json!({"something": ["new", 1, null]}), None);
        assert!(l.videos.is_empty() && l.channels.is_empty() && l.more.is_none());
        assert_eq!(seconds("LIVE"), None);
        assert_eq!(seconds("1:02:03"), Some(3723));
    }
}

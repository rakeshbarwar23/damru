//! What YouTube's own site shows: search, channel pages, and a video's details with what's
//! related to it, asked of the same web API the site uses, with no account.
//!
//! The reading of its answers follows Linen's (crates/core/src/yt.rs, GPL-3.0-or-later).
//! YouTube changes them now and then, so shapes that aren't known are skipped rather than
//! failing the whole page. Shorts are kept apart from the other videos.

use std::collections::HashSet;

use serde_json::{Value, json};

use crate::account::Playlist;
use crate::model::{Thumb, Video};
use crate::yt::post;

/// The "Videos" tab of a channel's page.
const TAB_VIDEOS: &str = "EgZ2aWRlb3PyBgQKAjoA";
/// Its "Shorts", "Live" and "Playlists" tabs, and the search in it.
const TAB_SHORTS: &str = "EgZzaG9ydHPyBgUKA5oBAA==";
const TAB_LIVE: &str = "EgdzdHJlYW1z8gYECgJ6AA==";
const TAB_PLAYLISTS: &str = "EglwbGF5bGlzdHPyBgoKCEIGCgIQaCIA";
const TAB_SEARCH: &str = "EgZzZWFyY2jyBgQKAloA";

/// A part of a channel's page.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tab<'a> {
    Videos,
    Shorts,
    Live,
    Playlists,
    /// What's in it for these words.
    Search(&'a str),
}

/// What a search is narrowed to, as YouTube numbers it; 0 is anything.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Sift {
    /// 1 videos, 2 channels, 3 playlists, 9 Shorts, and [`Sift::LIVE`].
    pub kind: u8,
    /// Put up 2 today, 3 this week, 4 this month, 5 this year.
    pub when: u8,
    /// 4 under 3 minutes, 5 up to 20, 2 over.
    pub long: u8,
    /// The most watched first.
    pub popular: bool,
}

impl Sift {
    /// What's on now, which YouTube has as a feature rather than a kind.
    pub const LIVE: u8 = 100;

    /// As the site's own addresses have it: a small protobuf message in base64.
    fn params(self) -> Option<String> {
        use base64::Engine as _;
        let mut inner = Vec::new();
        for (field, v) in [(0x08, self.when), (0x10, if self.kind == Self::LIVE { 0 } else { self.kind }), (0x18, self.long), (0x40, u8::from(self.kind == Self::LIVE))] {
            if v > 0 {
                inner.extend([field, v]);
            }
        }
        let mut all = if self.popular { vec![0x08, 3] } else { Vec::new() };
        if !inner.is_empty() {
            all.extend([0x12, inner.len() as u8]);
            all.extend(inner);
        }
        (!all.is_empty()).then(|| base64::engine::general_purpose::STANDARD.encode(all))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Channel {
    pub id: String,
    pub name: String,
    pub avatar: Option<String>,
    pub banner: Option<String>,
    /// As YouTube puts it: "@Blender · 1.26M subscribers · 1.5K videos".
    pub meta: String,
    pub about: String,
    /// It has a "Shorts" tab, and the others.
    pub shorts: bool,
    pub live: bool,
    pub playlists: bool,
}

/// Some of a list; `more` asks for the next part.
#[derive(Clone, Debug, Default)]
pub struct Listing {
    pub videos: Vec<Video>,
    pub shorts: Vec<Video>,
    /// Topics it can be narrowed to, and what asks for each.
    pub topics: Vec<(String, String)>,
    /// Rows of videos with a name, and of charts.
    pub shelves: Vec<(String, Vec<Video>)>,
    pub charts: Vec<(String, Vec<Playlist>)>,
    pub channels: Vec<Channel>,
    /// A search's playlists, or a channel's.
    pub playlists: Vec<Playlist>,
    /// The orders a channel's videos can be in, and what asks for each; the first is the one they come in.
    pub sorts: Vec<(String, String)>,
    /// What YouTube searched for instead, taking the words for a slip.
    pub instead: Option<String>,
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

pub async fn search(http: &reqwest::Client, query: &str, sift: Sift, more: Option<&str>) -> anyhow::Result<Listing> {
    let ask = more.map_or_else(|| json!({"query": query, "params": sift.params()}), |c| json!({"continuation": c}));
    Ok(read_search(&post(http, "search", &body(ask)).await?))
}

fn read_search(answer: &Value) -> Listing {
    let mut out = listing(answer, None);
    out.playlists = read_lists(answer);
    out.instead = find(answer, "showingResultsForRenderer").first().map(|r| text(&r["correctedQuery"])).filter(|q| !q.is_empty());
    out
}

/// The playlists in `answer`, but for mixes, which are cards among the videos.
fn read_lists(answer: &Value) -> Vec<Playlist> {
    crate::account::read_playlists(answer).into_iter().filter(|p| !p.id.starts_with("RD")).collect()
}

/// How a search may go on that begins with `typed`.
pub async fn suggest(http: &reqwest::Client, typed: &str) -> anyhow::Result<Vec<String>> {
    let url = url::Url::parse_with_params(&format!("{}/complete/search", crate::yt::host("https://suggestqueries.google.com")), [("client", "firefox"), ("ds", "yt"), ("oe", "utf-8"), ("q", typed)])?;
    let said = http.get(url).header("User-Agent", crate::yt::UA).timeout(std::time::Duration::from_secs(5)).send().await?.error_for_status()?.bytes().await?;
    let said: Value = serde_json::from_slice(&said)?;
    Ok(said[1].as_array().into_iter().flatten().filter_map(|s| s.as_str()).map(str::to_owned).collect())
}

/// A part of a channel, the newest first. `key`: its id, or its "@handle".
pub async fn channel(http: &reqwest::Client, key: &str, tab: Tab<'_>, more: Option<&str>, known: Option<&Channel>) -> anyhow::Result<Listing> {
    if let Some(c) = more {
        return Ok(read_channel(&post(http, "browse", &body(json!({"continuation": c}))).await?, known, tab));
    }
    let id = if key.starts_with('@') {
        let found = post(http, "navigation/resolve_url", &body(json!({"url": format!("https://www.youtube.com/{key}")}))).await?;
        found["endpoint"]["browseEndpoint"]["browseId"].as_str().filter(|id| id.starts_with("UC")).ok_or_else(|| anyhow::anyhow!("{}", crate::tr!("channel-not-found")))?.to_owned()
    } else {
        key.to_owned()
    };
    let params = match tab {
        Tab::Videos => TAB_VIDEOS,
        Tab::Shorts => TAB_SHORTS,
        Tab::Live => TAB_LIVE,
        Tab::Playlists => TAB_PLAYLISTS,
        Tab::Search(_) => TAB_SEARCH,
    };
    let mut ask = json!({"browseId": id, "params": params});
    if let Tab::Search(q) = tab {
        ask["query"] = q.into();
    }
    let answer = post(http, "browse", &body(ask)).await?;
    let whose = channel_info(&answer, &id);
    let mut found = read_channel(&answer, Some(&whose), tab);
    found.channel = Some(whose);
    Ok(found)
}

fn read_channel(answer: &Value, whose: Option<&Channel>, tab: Tab) -> Listing {
    let mut out = listing(answer, whose);
    if matches!(tab, Tab::Playlists | Tab::Search(_)) {
        out.playlists = read_lists(answer);
    }
    if !matches!(tab, Tab::Playlists) {
        let chips = find(answer, "chipViewModel");
        out.sorts = chips.iter().filter_map(|c| Some((c["text"].as_str()?.to_owned(), find(&c["tapCommand"], "continuationCommand").first()?["token"].as_str()?.to_owned()))).collect();
    }
    out
}

/// The page of YouTube's charts, and the tab of it with the music's.
const CHARTS: &str = "FEhype_leaderboard";
const TAB_MUSIC: &str = "charts_tab";

/// YouTube's charts for the country the connection is in: the music's, or (`hyped`) the videos of
/// small channels their viewers have hyped.
pub async fn charts(http: &reqwest::Client, hyped: bool) -> anyhow::Result<Listing> {
    let here = |ask: Value| {
        let mut ask = body(ask);
        // Without a country YouTube goes by where it's asked from.
        ask["context"]["client"].as_object_mut().expect("just made").remove("gl");
        ask
    };
    let first = post(http, "browse", &here(json!({"browseId": CHARTS}))).await?;
    if hyped {
        return Ok(read_charts(&first));
    }
    let tabs = find(&first, "tabRenderer");
    let Some(tab) = tabs.iter().find(|t| t["tabIdentifier"] == TAB_MUSIC) else { return Ok(Listing::default()) };
    if tab["selected"] == true {
        return Ok(read_charts(&first));
    }
    Ok(read_charts(&post(http, "browse", &here(json!({"browseId": CHARTS, "params": tab["endpoint"]["browseEndpoint"]["params"]}))).await?))
}

fn read_charts(answer: &Value) -> Listing {
    let mut out = Listing::default();
    for s in find(answer, "shelfRenderer") {
        let name = text(&s["title"]);
        let charts = crate::account::read_playlists(&s["content"]);
        if !charts.is_empty() {
            out.charts.push((name, charts));
            continue;
        }
        let videos = listing(&s["content"], None).videos;
        if !videos.is_empty() {
            out.shelves.push((name, videos));
        }
    }
    out
}

/// A public playlist's videos.
pub async fn playlist(http: &reqwest::Client, id: &str, more: Option<&str>) -> anyhow::Result<Listing> {
    let ask = more.map_or_else(|| json!({"browseId": format!("VL{id}")}), |c| json!({"continuation": c}));
    Ok(listing(&post(http, "browse", &body(ask)).await?, None))
}

/// Some of the mix `id`, around `video`: its name, and what's in it.
pub async fn mix(http: &reqwest::Client, id: &str, video: &str) -> anyhow::Result<(String, Vec<Video>)> {
    read_mix(&post(http, "next", &body(json!({"videoId": video, "playlistId": id}))).await?)
}

pub fn read_mix(answer: &Value) -> anyhow::Result<(String, Vec<Video>)> {
    let list = find(answer, "playlist").into_iter().find_map(|p| Some(&p["playlist"]).filter(|p| p["contents"].is_array())).ok_or_else(|| anyhow::anyhow!("{}", crate::tr!("mix-none")))?;
    let videos = find(&list["contents"], "playlistPanelVideoRenderer").into_iter().filter_map(|v| video(v, None)).collect();
    let name = list["title"].as_str().map_or_else(|| text(&list["title"]), str::to_owned);
    Ok((name, videos))
}

/// Shorts one after another, as YouTube picks them with no account: the start, or the part `more`
/// asks for.
pub async fn shorts(http: &reqwest::Client, more: Option<&str>) -> anyhow::Result<Listing> {
    let (first, token) = match more {
        Some(m) => (None, m.to_owned()),
        None => read_first_short(&post(http, "reel/reel_item_watch", &body(first_short())).await?)?,
    };
    Ok(read_shorts(first, &post(http, "reel/reel_watch_sequence", &body(json!({"sequenceParams": token}))).await?))
}

/// What the Short `id` is called and whose it is, which the feed doesn't say: from what YouTube
/// gives sites that link to a video.
pub async fn name(http: &reqwest::Client, id: &str) -> anyhow::Result<(String, String)> {
    let url = url::Url::parse_with_params(&format!("{}/oembed", crate::yt::host("https://www.youtube.com")), [("format", "json"), ("url", &format!("https://www.youtube.com/shorts/{id}"))])?;
    let said: Value = http.get(url).header("User-Agent", crate::yt::UA).timeout(std::time::Duration::from_secs(10)).send().await?.error_for_status()?.json().await?;
    let part = |k: &str| said[k].as_str().unwrap_or_default().to_owned();
    Ok((part("title"), part("author_name")))
}

/// What asks for a Short to begin with.
pub fn first_short() -> Value {
    json!({"params": "CA8=", "inputType": "REEL_WATCH_INPUT_TYPE_SEEDLESS", "disablePlayerResponse": true})
}

/// It, and what asks for those after it.
pub fn read_first_short(answer: &Value) -> anyhow::Result<(Option<Video>, String)> {
    let token = answer["sequenceContinuation"].as_str().ok_or_else(|| anyhow::anyhow!("{}", crate::tr!("shorts-none")))?;
    Ok((reel(&answer["replacementEndpoint"]), token.to_owned()))
}

/// `first`, and the Shorts in `answer`. The next part is asked for as this one was.
pub fn read_shorts(first: Option<Video>, answer: &Value) -> Listing {
    let mut out = Listing { shorts: first.into_iter().collect(), ..Default::default() };
    for v in answer["entries"].as_array().into_iter().flatten().filter_map(|e| reel(&e["command"])) {
        if !out.shorts.iter().any(|o| o.id == v.id) {
            out.shorts.push(v);
        }
    }
    out.more = answer["continuationEndpoint"]["continuationCommand"]["token"].as_str().map(str::to_owned);
    out
}

/// The Short a command opens: only the first of some comes with its title. No advertisements.
fn reel(command: &Value) -> Option<Video> {
    let r = &command["reelWatchEndpoint"];
    let id = r["videoId"].as_str().filter(|id| !id.is_empty() && r["adClientParams"]["isAd"] != true)?;
    let d = &r["unserializedPrefetchData"]["playerResponse"]["videoDetails"];
    let said = |k: &str| d[k].as_str().unwrap_or_default().to_owned();
    Some(Video {
        title: said("title"),
        channel: said("author"),
        channel_id: d["channelId"].as_str().map(str::to_owned),
        duration: d["lengthSeconds"].as_str().and_then(|s| s.parse().ok()).filter(|s| *s > 0),
        ..short(id)
    })
}

fn short(id: &str) -> Video {
    Video { id: id.to_owned(), thumbs: thumbs(id), short: true, ..Default::default() }
}

/// A Short's upright picture, a card's size.
pub fn tall(id: &str) -> String {
    format!("{}/vi/{id}/oar2.jpg{}", crate::yt::host("https://i.ytimg.com"), crate::images::SMALL)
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
    // Those with nothing to ask for are the one in use, and YouTube's own form for making one.
    out.topics = find(answer, "chipCloudChipRenderer").iter().filter(|c| c["content"].is_null() && c["isSelected"] != true).filter_map(|c| Some((text(&c["text"]), c["navigationEndpoint"]["continuationCommand"]["token"].as_str()?.to_owned()))).filter(|(name, _)| !name.is_empty()).collect();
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
            // Rows of Shorts: whatever is in them is one.
            "reelShelfRenderer" | "gridShelfViewModel" => {
                let mut row = Listing::default();
                collect(v, &mut row, &mut HashSet::new(), whose);
                let all = row.shorts.into_iter().chain(row.videos.into_iter().map(|v| Video { short: true, ..v }));
                out.shorts.extend(all.filter(|h| seen.insert(h.id.clone())));
            }
            "shortsLockupViewModel" => out.shorts.extend(short_card(v, whose).filter(|h| seen.insert(h.id.clone()))),
            "reelItemRenderer" => {
                let id = v["videoId"].as_str().filter(|id| !id.is_empty());
                let card = id.map(|id| Video { title: text(&v["headline"]), info: text(&v["viewCountText"]), ..short(id) });
                out.shorts.extend(card.filter(|h| seen.insert(h.id.clone())));
            }
            // Advertisements.
            "adSlotRenderer" | "promotedVideoRenderer" | "promotedSparklesWebRenderer" => {}
            "videoRenderer" | "compactVideoRenderer" | "gridVideoRenderer" | "playlistVideoRenderer" => {
                place(out, video(v, whose).filter(|h| seen.insert(h.id.clone())), is_short(v));
            }
            "lockupViewModel" => {
                if v["contentType"] == "LOCKUP_CONTENT_TYPE_VIDEO" {
                    place(out, lockup(v, whose).filter(|h| seen.insert(h.id.clone())), is_short(v));
                } else {
                    out.videos.extend(mix_card(v).filter(|m| seen.insert(m.mix.clone().unwrap_or_default())));
                }
            }
            // The older card of a mix.
            "radioRenderer" | "compactRadioRenderer" => {
                let first = v["navigationEndpoint"]["watchEndpoint"]["videoId"].as_str();
                let card = first.zip(v["playlistId"].as_str()).map(|(id, mix)| Video { id: id.to_owned(), title: text(&v["title"]), channel: text(&v["longBylineText"]), thumbs: thumbs(id), mix: Some(mix.to_owned()), ..Default::default() });
                out.videos.extend(card.filter(|m| seen.insert(m.mix.clone().unwrap_or_default())));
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

/// A mix's card: a list whose id says that it's one. Other playlists aren't listed.
fn mix_card(v: &Value) -> Option<Video> {
    let mix = v["contentId"].as_str().filter(|id| id.starts_with("RD"))?;
    let first = find(&v["rendererContext"], "watchEndpoint").iter().find_map(|w| w["videoId"].as_str());
    // Else its picture is the first one's.
    let pictured = || image(&find(&v["contentImage"], "image").first().copied()?.clone())?.split_once("/vi/")?.1.split('/').next().map(str::to_owned);
    let id = first.map(str::to_owned).or_else(pictured).filter(|id| !id.is_empty())?;
    let meta = &v["metadata"]["lockupMetadataViewModel"];
    let who = find(&meta["metadata"], "metadataParts").first().map(|p| text(&p[0]["text"])).unwrap_or_default();
    Some(Video { title: text(&meta["title"]), channel: who, thumbs: thumbs(&id), id, mix: Some(mix.to_owned()), ..Default::default() })
}

fn place(out: &mut Listing, found: Option<Video>, short: bool) {
    match found {
        Some(v) if short => out.shorts.push(Video { short, ..v }),
        v => out.videos.extend(v),
    }
}

/// A Short's card, on a channel's page or in a search: its title and views are on the picture.
fn short_card(v: &Value, whose: Option<&Channel>) -> Option<Video> {
    let id = find(&v["onTap"], "reelWatchEndpoint").iter().find_map(|r| r["videoId"].as_str())?;
    let said = &v["overlayMetadata"];
    let views = find(&said["secondRow"], "text").first().map(|t| text(t)).filter(|s| !s.is_empty()).unwrap_or_else(|| text(&said["secondaryText"]));
    Some(Video { title: text(&said["primaryText"]), info: views, channel: whose.map(|c| c.name.clone()).unwrap_or_default(), channel_id: whose.map(|c| c.id.clone()), ..short(id) })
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
    let length = || find(&v["thumbnailOverlays"], "thumbnailOverlayTimeStatusRenderer").iter().find_map(|t| seconds(&text(&t["text"])));
    let duration = seconds(&text(&v["lengthText"])).or_else(length);
    // "#1 hyped".
    let rank = find(&v["badges"], "metadataBadgeRenderer").iter().find_map(|b| b["label"].as_str().filter(|l| l.starts_with('#'))).unwrap_or_default().to_owned();
    Some(Video {
        title: text(&v["title"]),
        channel: Some(text(by)).filter(|s| !s.is_empty()).or(whose.map(|c| c.name.clone())).unwrap_or_default(),
        channel_id: channel_id.or(whose.map(|c| c.id.clone())),
        live: duration.is_none() && (views.contains("watching") || v["badges"].to_string().contains("LIVE")),
        duration,
        info: info([rank, views, text(&v["publishedTimeText"])]),
        thumbs: thumbs(&id),
        id,
        short: false,
        mix: None,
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
    let tabs = find(answer, "tabRenderer");
    let has = |name: &str| tabs.iter().any(|t| t["title"] == name);
    let mut c = Channel { id: id.to_owned(), shorts: has("Shorts"), live: has("Live"), playlists: has("Playlists"), ..Default::default() };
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
        out.related.retain(|v| v.id != id || v.mix.is_some());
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
    fn a_search_gives_videos_channels_and_shorts_but_no_ads() {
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
        assert_eq!(l.shorts.iter().map(|v| (v.id.as_str(), v.short)).collect::<Vec<_>>(), [("short", true), ("short2", true)]);
    }

    #[test]
    fn a_search_is_narrowed_as_the_site_does() {
        let of = |kind, when, long, popular| Sift { kind, when, long, popular }.params().unwrap_or_default();
        assert_eq!([of(0, 0, 0, false), of(1, 0, 0, false), of(3, 0, 0, false), of(0, 2, 0, false), of(0, 0, 4, false), of(Sift::LIVE, 0, 0, false), of(0, 0, 0, true)], ["", "EgIQAQ==", "EgIQAw==", "EgIIAg==", "EgIYBA==", "EgJAAQ==", "CAM="]);
    }

    #[test]
    fn a_search_has_playlists_and_what_it_took_the_words_for() {
        let list = |id: &str| json!({"lockupViewModel": {"contentType": "LOCKUP_CONTENT_TYPE_PLAYLIST", "contentId": id, "metadata": {"lockupMetadataViewModel": {"title": {"content": "L"}}}}});
        let l = read_search(&json!([list("PLx"), list("RDx"), {"showingResultsForRenderer": {"correctedQuery": {"runs": [{"text": "blender "}, {"text": "tutorial"}]}}}]));
        assert_eq!(l.playlists.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["PLx"]);
        assert_eq!(l.instead.as_deref(), Some("blender tutorial"));
    }

    #[test]
    fn a_channel_says_its_tabs_and_orders() {
        let chip = |name: &str| json!({"chipViewModel": {"text": name, "tapCommand": {"innertubeCommand": {"continuationCommand": {"token": format!("t-{name}")}}}}});
        let answer = json!([{"tabRenderer": {"title": "Live"}}, {"tabRenderer": {"title": "Playlists"}}, chip("Latest"), chip("Popular")]);
        let c = channel_info(&answer, "UCx");
        assert!(c.live && c.playlists && !c.shorts);
        assert_eq!(read_channel(&answer, Some(&c), Tab::Videos).sorts[1], ("Popular".to_owned(), "t-Popular".to_owned()));
    }

    #[test]
    fn a_shorts_card_has_its_title_and_views() {
        let answer = json!({"tabs": [{"tabRenderer": {"title": "Shorts", "content": {"richItemRenderer": {"content": {"shortsLockupViewModel": {
            "inlinePlayerData": {"onVisible": {"innertubeCommand": {"watchEndpoint": {"videoId": "preview"}}}},
            "onTap": {"innertubeCommand": {"reelWatchEndpoint": {"videoId": "s1"}}},
            "overlayMetadata": {"primaryText": {"content": "Extrude"}, "secondRow": {"metadataParts": [{"text": {"content": "16K views"}}]}},
        }}}}}}]});
        assert!(channel_info(&answer, "UCx").shorts && !channel_info(&json!({}), "UCx").shorts);
        let whose = Channel { id: "UCx".into(), name: "Blender".into(), ..Default::default() };
        let l = listing(&answer, Some(&whose));
        assert!(l.videos.is_empty());
        let v = &l.shorts[0];
        assert_eq!((v.id.as_str(), v.title.as_str(), v.info.as_str(), v.channel.as_str(), v.short), ("s1", "Extrude", "16K views", "Blender", true));
        assert!(tall(&v.id).ends_with("/vi/s1/oar2.jpg#small"));
    }

    #[test]
    fn mixes_are_cards_beside_the_videos_theyre_from() {
        let card = |id: &str, context: Value| json!({"lockupViewModel": {"contentType": "LOCKUP_CONTENT_TYPE_PLAYLIST", "contentId": id,
            "contentImage": {"x": {"image": {"sources": [{"url": "https://i.ytimg.com/vi/pic/hq.jpg", "width": 480}]}}}, "rendererContext": context,
            "metadata": {"lockupMetadataViewModel": {"title": {"content": "Mix - Roots"}, "metadata": {"contentMetadataViewModel": {"metadataRows": [{"metadataParts": [{"text": {"content": "Bintu Pabra, and more"}}, {"text": {"content": "Playlist"}}]}]}}}}}});
        let answer = json!([{"videoRenderer": {"videoId": "one", "title": {"simpleText": "Roots"}}}, card("RDone", json!({"a": {"watchEndpoint": {"videoId": "one"}}})), card("RDMM", json!({})), card("PLmine", json!({}))]);
        let l = listing(&answer, None);
        assert_eq!(l.videos.iter().map(|v| (v.id.as_str(), v.mix.as_deref())).collect::<Vec<_>>(), [("one", None), ("one", Some("RDone")), ("pic", Some("RDMM"))]);
        assert_eq!((l.videos[1].title.as_str(), l.videos[1].channel.as_str()), ("Mix - Roots", "Bintu Pabra, and more"));
        assert!(!l.videos[0].same(&l.videos[1]) && l.videos[0].as_mix().same(&l.videos[1]));
        let panel = json!({"playlist": {"playlist": {"title": "Mix - Roots", "contents": [{"playlistPanelVideoRenderer": {"videoId": "one", "title": {"simpleText": "Roots"}, "lengthText": {"simpleText": "4:11"}}}, {"other": {}}]}}});
        let (name, videos) = read_mix(&panel).unwrap();
        assert_eq!((name.as_str(), videos.len(), videos[0].duration), ("Mix - Roots", 1, Some(251)));
        assert!(read_mix(&json!({})).is_err());
    }

    #[test]
    fn topics_leave_out_the_one_in_use_and_youtubes_form() {
        let chip = |name: &str, token: &str| json!({"chipCloudChipRenderer": {"text": {"runs": [{"text": name}]}, "navigationEndpoint": {"continuationCommand": {"token": token}}}});
        let mut form = chip("Custom feed", "f");
        form["chipCloudChipRenderer"]["content"] = json!({"chipContentLoaderViewModel": {}});
        let answer = json!([form, {"chipCloudChipRenderer": {"text": {"simpleText": "All"}, "isSelected": true}}, chip("Mixes", "m"), chip("New to you", "n")]);
        assert_eq!(listing(&answer, None).topics, [("Mixes".to_owned(), "m".to_owned()), ("New to you".to_owned(), "n".to_owned())]);
    }

    #[test]
    fn charts_are_rows_of_lists_or_of_ranked_videos() {
        let shelf = |name: &str, item: Value| json!({"shelfRenderer": {"title": {"simpleText": name}, "content": {"horizontalListRenderer": {"items": [item]}}}});
        let answer = json!([
            shelf("Daily charts", json!({"lockupViewModel": {"contentType": "LOCKUP_CONTENT_TYPE_PLAYLIST", "contentId": "PLx", "contentImage": {"thumbnailBadgeViewModel": {"text": "100 videos"}}, "metadata": {"lockupMetadataViewModel": {"title": {"content": "Top 100 Songs India"}}}}})),
            shelf("Gaming", json!({"gridVideoRenderer": {"videoId": "h", "title": {"simpleText": "H"}, "shortBylineText": {"runs": [{"text": "Me and 6 more"}]}, "badges": [{"metadataBadgeRenderer": {"label": "#1 hyped"}}], "thumbnailOverlays": [{"thumbnailOverlayTimeStatusRenderer": {"text": {"simpleText": "10:26"}}}]}})),
        ]);
        let l = read_charts(&answer);
        assert_eq!((l.charts[0].0.as_str(), l.charts[0].1[0].name.as_str(), l.charts[0].1[0].count.as_str()), ("Daily charts", "Top 100 Songs India", "100 videos"));
        let v = &l.shelves[0].1[0];
        assert_eq!((v.info.as_str(), v.channel.as_str(), v.duration, v.live), ("#1 hyped", "Me and 6 more", Some(626), false));
    }

    #[test]
    fn the_feed_of_shorts_starts_and_goes_on_without_ads() {
        let first = json!({"sequenceContinuation": "tok", "replacementEndpoint": {"reelWatchEndpoint": {"videoId": "a"}}});
        let (a, token) = read_first_short(&first).unwrap();
        assert_eq!(token, "tok");
        let answer = json!({"entries": [
            {"command": {"reelWatchEndpoint": {"videoId": "a"}}},
            {"command": {"reelWatchEndpoint": {"videoId": "ad", "adClientParams": {"isAd": true}}}},
            {"command": {"reelWatchEndpoint": {"videoId": "b", "unserializedPrefetchData": {"playerResponse": {"videoDetails": {"title": "B", "author": "Me", "channelId": "UCb", "lengthSeconds": "31"}}}}}},
            {"command": {"reelWatchEndpoint": {}}},
        ], "continuationEndpoint": {"continuationCommand": {"token": "more"}}});
        let l = read_shorts(a, &answer);
        assert_eq!(l.shorts.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!((l.shorts[1].title.as_str(), l.shorts[1].duration, l.shorts[1].short, l.more.as_deref()), ("B", Some(31), true, Some("more")));
        assert!(read_first_short(&json!({})).is_err());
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

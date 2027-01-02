//! Asks YouTube for a video: its details and the HLS playlist Apple's player takes, the way
//! ytm-rs does (`innertube.rs`). Mirrors yt-dlp's `visionos` client; YouTube can change it
//! at any time, so update the two together.

use std::time::Duration;

use serde_json::{Value, json};

use crate::model::{Thumb, Video};

/// Sent with every request for the video, the player's own included.
pub const UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
const TIMEOUT: Duration = Duration::from_secs(15);

/// A video ready to play.
#[derive(Clone, Debug)]
pub struct Stream {
    pub video: Video,
    pub hls: String,
    pub tracks: Vec<crate::extras::Track>,
    pub board: Option<crate::extras::Board>,
    /// How much louder than YouTube's own level it was made, decibels.
    pub loud: Option<f32>,
    /// The files it's also there as, the picture's and the sound's apart (downloads.rs).
    pub files: Vec<File>,
}

/// What a file is coded in: the later here, the more apps play it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Codec {
    Av1,
    Vp9,
    H264,
    /// Sound.
    Aac,
}

/// A video's picture in one size, or its sound.
#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub itag: u32,
    pub url: String,
    pub bytes: u64,
    pub lines: u32,
    pub fps: u32,
    pub codec: Codec,
    pub hdr: bool,
    /// WebM rather than MP4.
    pub webm: bool,
    /// Sound in the video's own language, not a dub.
    pub original: bool,
    pub bitrate: u32,
    /// Which of a dubbed video's sounds it is.
    pub track: Option<String>,
}

/// The site's own client, for what the site shows (`browse.rs`).
pub const WEB_VERSION: &str = "2.20260101.00.00";

/// Where YouTube and its pictures are. Dev hook, in debug builds: FLICK_API=<address> has a
/// stand-in answer for both.
pub fn host(real: &'static str) -> &'static str {
    static STAND_IN: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    STAND_IN.get_or_init(|| std::env::var("FLICK_API").ok().filter(|_| cfg!(debug_assertions))).as_deref().unwrap_or(real)
}

pub async fn post(http: &reqwest::Client, endpoint: &str, body: &Value) -> anyhow::Result<Value> {
    let resp = http
        .post(format!("{}/youtubei/v1/{endpoint}?prettyPrint=false", host("https://www.youtube.com")))
        .header("User-Agent", UA)
        .header("Origin", "https://www.youtube.com")
        .timeout(TIMEOUT)
        .json(body)
        .send()
        .await?
        .error_for_status()?;
    Ok(resp.json().await?)
}

/// An anonymous visitor ID, which the player call needs: any web request hands one out.
pub async fn visitor(http: &reqwest::Client) -> anyhow::Result<String> {
    let web = json!({"context": {"client": {"clientName": "WEB", "clientVersion": WEB_VERSION, "hl": "en", "gl": "US"}}});
    let answer = post(http, "guide", &web).await?;
    let id = answer["responseContext"]["visitorData"].as_str().unwrap_or_default();
    anyhow::ensure!(!id.is_empty(), "YouTube gave no visitor ID");
    Ok(id.to_owned())
}

pub async fn resolve(http: &reqwest::Client, visitor: &str, id: &str) -> anyhow::Result<Stream> {
    let body = json!({
        "context": {"client": {
            "clientName": "VISIONOS", "clientVersion": "1.02",
            "deviceMake": "Apple", "deviceModel": "RealityDevice17,1",
            "osName": "visionOS", "osVersion": "26.5.23O471",
            "userAgent": UA, "hl": "en", "gl": "US", "visitorData": visitor,
        }},
        "videoId": id, "contentCheckOk": true, "racyCheckOk": true,
    });
    parse(id, &post(http, "player", &body).await?)
}

/// YouTube takes this connection for a bot's. It's no use to ask again soon.
#[derive(Debug)]
pub struct Bot;

impl std::fmt::Display for Bot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(crate::tr!("video-bot"))
    }
}

impl std::error::Error for Bot {}

fn parse(id: &str, resp: &Value) -> anyhow::Result<Stream> {
    let status = &resp["playabilityStatus"];
    if status["status"] != "OK" {
        let why = status["reason"].as_str().or(status["messages"][0].as_str()).unwrap_or("no reason given");
        if status["status"] == "LOGIN_REQUIRED" && why.contains("not a bot") {
            return Err(Bot.into());
        }
        anyhow::bail!("{}", crate::tr!("video-refused", reason = why));
    }
    let hls = resp["streamingData"]["hlsManifestUrl"].as_str().ok_or_else(|| anyhow::anyhow!("{}", crate::tr!("video-no-stream")))?;
    let d = &resp["videoDetails"];
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let size = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or(0);
    let listed = d["thumbnail"]["thumbnails"].as_array().into_iter().flatten();
    let mut thumbs: Vec<Thumb> = listed.map(|t| Thumb { url: text(&t["url"]), width: size(&t["width"]), height: size(&t["height"]) }).filter(|t| t.url.starts_with("https://")).collect();
    if thumbs.is_empty() {
        thumbs = crate::browse::thumbs(id);
    }
    Ok(Stream {
        video: Video {
            id: id.to_owned(),
            title: text(&d["title"]),
            channel: text(&d["author"]),
            channel_id: d["channelId"].as_str().map(str::to_owned),
            // A live stream says 0.
            duration: d["lengthSeconds"].as_str().and_then(|s| s.parse().ok()).filter(|s| *s > 0),
            thumbs,
            live: d["isLive"].as_bool().unwrap_or(false),
            info: String::new(),
            short: false,
            mix: None,
        },
        hls: hls.to_owned(),
        tracks: crate::extras::tracks(resp),
        board: crate::extras::Board::read(resp, d["lengthSeconds"].as_str().and_then(|s| s.parse().ok())),
        loud: loudness(resp),
        files: resp["streamingData"]["adaptiveFormats"].as_array().into_iter().flatten().filter_map(file).collect(),
    })
}

fn file(f: &Value) -> Option<File> {
    let kind = f["mimeType"].as_str()?;
    let has = |c: &str| kind.contains(c);
    let codec = match () {
        () if has("avc1") => Codec::H264,
        () if has("vp9") || has("vp09") => Codec::Vp9,
        () if has("av01") => Codec::Av1,
        () if kind.starts_with("audio/mp4") && has("mp4a.40") => Codec::Aac,
        () => return None,
    };
    let n = |k: &str| f[k].as_u64().and_then(|n| u32::try_from(n).ok()).unwrap_or(0);
    Some(File {
        itag: n("itag"),
        url: f["url"].as_str()?.to_owned(),
        bytes: f["contentLength"].as_str()?.parse().ok().filter(|b| *b > 0)?,
        lines: if codec == Codec::Aac { 0 } else { lines(n("width"), n("height")) },
        fps: n("fps"),
        codec,
        hdr: has("vp09.02") || f["colorInfo"]["transferCharacteristics"].as_str().is_some_and(|t| t.contains("2084") || t.contains("B67")),
        webm: has("/webm"),
        original: f["xtags"].as_str().map_or(f["audioTrack"]["audioIsDefault"] != false, is_original),
        bitrate: n("bitrate"),
        track: f["audioTrack"]["id"].as_str().map(str::to_owned),
    })
}

/// `xtags`, names and values in base64, says `acont=original` of a video's own sound, where a dub
/// has `acont=dubbed` (as ytm-rs reads it).
fn is_original(xtags: &str) -> bool {
    use base64::Engine as _;
    const PAIR: &[u8] = b"\x05acont\x12\x08original";
    base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(xtags.trim_end_matches('=')).is_ok_and(|b| b.windows(PAIR.len()).any(|w| w == PAIR))
}

fn loudness(resp: &Value) -> Option<f32> {
    let audio = &resp["playerConfig"]["audioConfig"];
    let formats = resp["streamingData"]["adaptiveFormats"].as_array().into_iter().flatten();
    let said = audio["loudnessDb"].as_f64().or_else(|| formats.filter_map(|f| f["loudnessDb"].as_f64()).next());
    said.map(|db| db as f32).filter(|db| db.is_finite())
}

/// A size the video comes in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quality {
    /// What it's called: 1080 for 1080p.
    pub lines: u32,
    pub width: u32,
    pub height: u32,
}

/// What a `width` × `height` picture is called: 1080 for 1920×1080, and for one the same
/// width with less height, or turned on its side.
pub fn lines(width: u32, height: u32) -> u32 {
    let (long, short) = (width.max(height), width.min(height));
    let exact = short.max((f64::from(long) * 9.0 / 16.0).round() as u32);
    // 854×480 and the like come out a line or two off.
    [144, 240, 360, 480, 720, 1080, 1440, 2160, 4320].into_iter().find(|l| exact.abs_diff(*l) * 50 <= *l).unwrap_or(exact)
}

/// The sizes the stream at `hls` comes in, the largest first, and the list that says so.
pub async fn qualities(http: &reqwest::Client, hls: &str) -> anyhow::Result<(Vec<Quality>, String)> {
    let list = http.get(hls).header("User-Agent", UA).timeout(TIMEOUT).send().await?.error_for_status()?.text().await?;
    Ok((read_qualities(&list), list))
}

/// The most lines YouTube makes in H.264. Above it there's only VP9 in what the player gets.
pub const PLAIN: u32 = 1080;

/// `list` cut down to its H.264 sizes, which is what Windows' player reads in such a stream,
/// and the lines and bits a second of each. A list without any stays whole.
#[cfg(any(windows, test))]
pub fn plain(list: &str) -> (String, Vec<(u32, u32)>) {
    use crate::downloads::attr;
    let (mut out, mut sizes) = (String::new(), Vec::new());
    let mut all = list.lines().map(str::trim).filter(|l| !l.is_empty());
    while let Some(tag) = all.next() {
        if tag.starts_with("#EXT-X-STREAM-INF:") {
            let Some(url) = all.next() else { break };
            if !attr(tag, "CODECS").is_none_or(|c| c.contains("avc1")) {
                continue;
            }
            let size = attr(tag, "RESOLUTION").and_then(|r| r.split_once('x')).and_then(|(w, h)| Some(lines(w.parse().ok()?, h.parse().ok()?)));
            if let Some((size, rate)) = size.zip(attr(tag, "BANDWIDTH").and_then(|b| b.parse().ok())) {
                sizes.push((size, rate));
            }
            out += &format!("{tag}\n{url}\n");
        } else if !tag.starts_with("#EXT-X-I-FRAME-STREAM-INF:") {
            out += &format!("{tag}\n");
        }
    }
    if sizes.is_empty() { (list.to_owned(), sizes) } else { (out, sizes) }
}

/// `list` cut down to its VP9 sizes, for more than [`PLAIN`] lines, and how many it then has:
/// the most that isn't over `wanted`. The Mac's player settles on one way of coding as it
/// starts, and left to itself takes H.264, which ends at 1080p. It starts with 1080p, which is
/// there in a moment, and goes up from it. `eased`: the smaller sizes stay in too, for a network
/// that can't keep up.
pub fn sharp(list: &str, wanted: u32, eased: bool) -> Option<(u32, String)> {
    use crate::downloads::attr;
    struct Size<'a> {
        lines: u32,
        rate: u64,
        hdr: bool,
        tag: &'a str,
        url: &'a str,
    }
    // Without an address of its own, a list can't have parts named only by where they lie from it.
    let whole = |u: &str| u.starts_with("https://") || u.starts_with("http://");
    let (mut sizes, mut rest) = (Vec::new(), Vec::new());
    let mut all = list.lines().map(str::trim).filter(|l| !l.is_empty());
    while let Some(tag) = all.next() {
        if tag.starts_with("#EXT-X-STREAM-INF:") {
            let url = all.next()?;
            let Some((w, h)) = attr(tag, "RESOLUTION").and_then(|r| r.split_once('x')).and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))) else { continue };
            let Some(codec) = attr(tag, "CODECS").and_then(|c| c.split(',').map(str::trim).find(|c| c.starts_with("vp09"))) else { continue };
            if !whole(url) {
                return None;
            }
            sizes.push(Size { lines: lines(w, h), rate: attr(tag, "BANDWIDTH").and_then(|b| b.parse().ok()).unwrap_or(0), hdr: codec.starts_with("vp09.02"), tag, url });
        } else if tag.starts_with("#EXT-X-MEDIA:") {
            if attr(tag, "URI").is_some_and(|u| !whole(u)) {
                return None;
            }
            rest.push(tag);
        } else if tag.starts_with('#') && !tag.starts_with("#EXT-X-I-FRAME-STREAM-INF:") {
            rest.push(tag);
        }
    }
    let most = |hdr: bool| sizes.iter().filter(|s| s.hdr == hdr && s.lines <= wanted && s.lines > PLAIN).map(|s| s.lines).max();
    // HDR only if there's nothing else.
    let (hdr, top) = most(false).map(|l| (false, l)).or_else(|| most(true).map(|l| (true, l)))?;
    sizes.retain(|s| s.hdr == hdr && s.lines <= top && (eased || s.lines >= PLAIN));
    // The first is what it starts with.
    sizes.sort_by_key(|s| std::cmp::Reverse((s.lines, s.rate)));
    // From the middle: the largest takes long to begin, and would stop at once again where it has.
    let from = sizes.iter().position(|s| s.lines <= if eased { 720 } else { PLAIN }).unwrap_or(0);
    if from > 0 {
        sizes[..=from].rotate_right(1);
    }
    let sizes = sizes.iter().flat_map(|s| [s.tag, s.url]);
    Some((top, rest.into_iter().chain(sizes).flat_map(|l| [l, "\n"]).collect()))
}

fn read_qualities(list: &str) -> Vec<Quality> {
    let mut found: Vec<Quality> = list
        .lines()
        .filter_map(|l| l.strip_prefix("#EXT-X-STREAM-INF:")?.split("RESOLUTION=").nth(1))
        .filter_map(|r| {
            let (w, h) = r.split([',', ' ']).next()?.split_once('x')?;
            let (width, height) = (w.parse().ok().filter(|w| *w > 0)?, h.parse().ok().filter(|h| *h > 0)?);
            Some(Quality { lines: lines(width, height), width, height })
        })
        .collect();
    found.sort_by_key(|q| std::cmp::Reverse((q.lines, q.width)));
    found.dedup_by_key(|q| q.lines);
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_gets_the_h264_sizes() {
        let list = "#EXTM3U\n#EXT-X-MEDIA:URI=\"a\",TYPE=AUDIO,GROUP-ID=\"234\"\n#EXT-X-STREAM-INF:BANDWIDTH=900,CODECS=\"avc1.4D401F,mp4a.40.2\",RESOLUTION=1280x720\nhttps://v/720\n#EXT-X-STREAM-INF:BANDWIDTH=800,CODECS=\"vp09.00.31.08\",RESOLUTION=1280x720\nhttps://v/vp9\n";
        let (out, sizes) = plain(list);
        assert_eq!(sizes, [(720, 900)]);
        assert!(out.contains("https://v/720") && out.contains("#EXT-X-MEDIA") && !out.contains("vp9") && !out.contains("vp09"));
        assert_eq!(plain("#EXTM3U\nx.ts\n").0, "#EXTM3U\nx.ts\n");
    }

    #[test]
    fn qualities_are_named_as_youtube_does_once_each() {
        let list = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1,CODECS=\"avc1,mp4a\",RESOLUTION=640x360,FRAME-RATE=30\nhttps://a\n#EXT-X-STREAM-INF:RESOLUTION=1920x1080,BANDWIDTH=9\nhttps://b\n#EXT-X-STREAM-INF:RESOLUTION=1920x1080,BANDWIDTH=12\nhttps://c\n#EXT-X-STREAM-INF:BANDWIDTH=3\nhttps://audio\n#EXT-X-STREAM-INF:RESOLUTION=0x0\nhttps://d\n";
        assert_eq!(read_qualities(list).iter().map(|q| q.lines).collect::<Vec<_>>(), [1080, 360]);
        assert!(read_qualities("<html>").is_empty());
        for (w, h, called) in [(1920, 1080, 1080), (1920, 804, 1080), (854, 480, 480), (1080, 1920, 1080), (720, 1280, 720), (3840, 1600, 2160), (426, 240, 240), (640, 480, 480), (1440, 1080, 1080)] {
            assert_eq!(lines(w, h), called, "{w}x{h}");
        }
    }

    #[test]
    fn above_1080_only_the_vp9_sizes_are_left() {
        let size = |codec: &str, size: &str, url: &str| format!("#EXT-X-STREAM-INF:BANDWIDTH=9,CODECS=\"{codec},mp4a.40.2\",RESOLUTION={size},FRAME-RATE=30,AUDIO=\"234\"\n{url}\n");
        let head = "#EXTM3U\n#EXT-X-INDEPENDENT-SEGMENTS\n#EXT-X-MEDIA:URI=\"https://a/own\",TYPE=AUDIO,GROUP-ID=\"234\"\n";
        let list = [head.to_owned(), size("avc1.64", "1920x1080", "https://v/h1080"), size("vp09.00.40", "1280x720", "https://v/720"), size("vp09.00.41", "1920x1080", "https://v/1080"), size("vp09.00.50", "2560x1440", "https://v/1440"), size("vp09.00.50", "3840x2160", "https://v/2160"), size("vp09.02.51", "3840x2160", "https://v/hdr")].concat();
        let urls = |l: &str| l.lines().filter(|l| !l.starts_with('#')).map(|u| u.rsplit('/').next().unwrap().to_owned()).collect::<Vec<_>>();
        let (lines, only) = sharp(&list, 2160, false).unwrap();
        assert_eq!((lines, urls(&only)), (2160, ["1080", "2160", "1440"].map(str::to_owned).to_vec()));
        assert!(only.starts_with(head));
        assert_eq!(urls(&sharp(&list, 1440, false).unwrap().1), ["1080", "1440"]);
        assert_eq!(urls(&sharp(&list, 2160, true).unwrap().1), ["720", "2160", "1440", "1080"]);
        assert_eq!(sharp(&list, 1080, false), None);
        // No VP9, only HDR, and a list that needs its own address.
        assert_eq!(sharp(&size("avc1.64", "1920x1080", "https://v/x"), 2160, false), None);
        assert_eq!(urls(&sharp(&size("vp09.02.51", "3840x2160", "https://v/hdr"), 4320, false).unwrap().1), ["hdr"]);
        assert_eq!(sharp(&size("vp09.00.51", "3840x2160", "v/2160"), 2160, false), None);
        assert_eq!(sharp("<html>", 2160, false), None);
    }

    #[test]
    fn reads_a_player_answer() {
        let answer = json!({
            "playabilityStatus": {"status": "OK"},
            "videoDetails": {
                "title": "Big Buck Bunny", "author": "Blender", "channelId": "UCx", "lengthSeconds": "635",
                "thumbnail": {"thumbnails": [{"url": "https://i.ytimg.com/vi/x/default.jpg", "width": 120, "height": 90}, {"url": "javascript:no"}]},
            },
            "streamingData": {"hlsManifestUrl": "https://manifest.example/x.m3u8", "adaptiveFormats": [
                {"itag": 299, "mimeType": "video/mp4; codecs=\"avc1.64002a\"", "url": "https://v/1", "contentLength": "1000", "width": 1920, "height": 1080, "fps": 60},
                {"itag": 140, "mimeType": "audio/mp4; codecs=\"mp4a.40.2\"", "url": "https://v/2", "contentLength": "50", "xtags": "ChEKBWFjb250EghvcmlnaW5hbA"},
                {"itag": 251, "mimeType": "audio/webm; codecs=\"opus\"", "url": "https://v/3", "contentLength": "50"},
                {"itag": 137, "mimeType": "video/mp4; codecs=\"avc1.64002a\"", "signatureCipher": "s=x", "contentLength": "50"},
            ]},
            "playerConfig": {"audioConfig": {"loudnessDb": 4.5}},
        });
        let s = parse("aqz-KE-bpKQ", &answer).unwrap();
        assert_eq!((s.video.id.as_str(), s.video.title.as_str(), s.video.channel.as_str()), ("aqz-KE-bpKQ", "Big Buck Bunny", "Blender"));
        assert_eq!((s.video.duration, s.video.thumbs.len()), (Some(635), 1));
        assert_eq!(s.loud, Some(4.5));
        assert_eq!(s.files.iter().map(|f| (f.itag, f.bytes, f.lines, f.fps, f.codec, f.original)).collect::<Vec<_>>(), [(299, 1000, 1080, 60, Codec::H264, true), (140, 50, 0, 0, Codec::Aac, true)]);
        assert_eq!(s.hls, "https://manifest.example/x.m3u8");
    }

    #[test]
    fn a_live_stream_has_no_length() {
        let answer = json!({"playabilityStatus": {"status": "OK"}, "videoDetails": {"lengthSeconds": "0"}, "streamingData": {"hlsManifestUrl": "u"}});
        assert_eq!(parse("x", &answer).unwrap().video.duration, None);
    }

    #[test]
    fn a_refusal_says_why() {
        let refused = json!({"playabilityStatus": {"status": "LOGIN_REQUIRED", "reason": "Sign in to confirm your age"}});
        assert!(parse("x", &refused).unwrap_err().to_string().contains("Sign in to confirm your age"));
        let bot = json!({"playabilityStatus": {"status": "LOGIN_REQUIRED", "reason": "Sign in to confirm you’re not a bot"}});
        assert!(parse("x", &bot).unwrap_err().is::<Bot>());
        assert!(parse("x", &json!({"playabilityStatus": {"status": "OK"}})).is_err());
    }
}

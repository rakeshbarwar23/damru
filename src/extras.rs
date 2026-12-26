//! What goes with a video besides its stream: subtitles, the small pictures its seek bar
//! shows, and the parts SponsorBlock has marked to skip.

use serde_json::Value;
use sha2::{Digest, Sha256};

// ------------------------------------------------------------------ subtitles

/// Subtitles in one language.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    /// "en", "pt-BR".
    pub lang: String,
    /// As YouTube names it: "English (auto-generated)".
    pub name: String,
    /// Made by YouTube from the sound.
    pub auto: bool,
    url: String,
}

/// What's said from `start` to `end`, seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub start: f32,
    pub end: f32,
    pub text: String,
}

pub fn tracks(player: &Value) -> Vec<Track> {
    let list = player["captions"]["playerCaptionsTracklistRenderer"]["captionTracks"].as_array().into_iter().flatten();
    list.filter_map(|t| {
        let name = t["name"]["simpleText"].as_str().map(str::to_owned).unwrap_or_else(|| t["name"]["runs"].as_array().into_iter().flatten().filter_map(|r| r["text"].as_str()).collect());
        let lang = t["languageCode"].as_str()?.to_owned();
        Some(Track { name: if name.is_empty() { lang.clone() } else { name }, lang, auto: t["kind"] == "asr", url: t["baseUrl"].as_str()?.to_owned() })
    })
    .collect()
}

/// The track for `lang`, its first part enough ("en" for "en-GB"): one somebody wrote before
/// one made from the sound. With none in it, whatever there is.
pub fn track_for<'a>(tracks: &'a [Track], lang: &str) -> Option<&'a Track> {
    let short = |l: &str| l.split('-').next().unwrap_or_default().to_owned();
    tracks.iter().min_by_key(|t| (short(&t.lang) != short(lang), t.auto, t.lang != lang))
}

pub async fn lines(http: &reqwest::Client, track: &Track) -> anyhow::Result<Vec<Line>> {
    let base = url::Url::parse(crate::yt::host("https://www.youtube.com"))?;
    let mut url = base.join(&track.url)?;
    anyhow::ensure!(url.host_str() == base.host_str() || url.host_str().is_some_and(|h| h.ends_with(".youtube.com")), "subtitles from elsewhere");
    let kept: Vec<(String, String)> = url.query_pairs().filter(|(k, _)| k != "fmt").map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
    url.query_pairs_mut().clear().extend_pairs(kept).append_pair("fmt", "json3");
    let answer = http.get(url).header("User-Agent", crate::yt::UA).timeout(std::time::Duration::from_secs(15)).send().await?.error_for_status()?.text().await?;
    Ok(read_lines(&serde_json::from_str(&answer)?))
}

fn read_lines(v: &Value) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for e in v["events"].as_array().into_iter().flatten() {
        let text: String = e["segs"].as_array().into_iter().flatten().filter_map(|s| s["utf8"].as_str()).collect();
        let text = text.trim();
        // The new line between two of the made ones is an event of its own.
        if text.is_empty() {
            continue;
        }
        let start = e["tStartMs"].as_f64().unwrap_or(0.0) as f32 / 1000.0;
        let long = e["dDurationMs"].as_f64().unwrap_or(4000.0) as f32 / 1000.0;
        out.push(Line { start, end: start + long, text: text.to_owned() });
    }
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    out
}

/// What's to show at `at`: the lines said then, the last two of them.
pub fn said(lines: &[Line], at: f32) -> Option<String> {
    let after = lines.partition_point(|l| l.start <= at);
    let on: Vec<&str> = lines[after.saturating_sub(4)..after].iter().filter(|l| at < l.end).map(|l| l.text.as_str()).collect();
    (!on.is_empty()).then(|| on[on.len().saturating_sub(2)..].join("\n"))
}

// ------------------------------------------------------------------ pictures for the seek bar

/// Small pictures of the video a few seconds apart, many on a sheet.
#[derive(Clone, Debug, PartialEq)]
pub struct Board {
    url: String,
    count: u32,
    cols: u32,
    rows: u32,
    /// Between two, seconds.
    every: f32,
    pub shape: f32,
}

/// One of them: its sheet's address, and where on it, 0 to 1.
pub type Shot = (String, [f32; 4]);

impl Board {
    /// YouTube's description: an address with blanks, then a part for each size, from `|` to
    /// `|`: width, height, how many, columns, rows, milliseconds between, name, signature.
    pub fn read(player: &Value, length: Option<u32>) -> Option<Self> {
        let spec = player["storyboards"]["playerStoryboardSpecRenderer"]["spec"].as_str()?;
        let mut parts = spec.split('|');
        let base = parts.next()?;
        // The largest.
        let (i, best) = parts.enumerate().last()?;
        let f: Vec<&str> = best.split('#').collect();
        let n = |k: usize| f.get(k)?.parse::<u32>().ok().filter(|n| *n > 0);
        let (w, h, count, cols, rows) = (n(0)?, n(1)?, n(2)?, n(3)?, n(4)?);
        // A short one has them evenly spaced, and says 0.
        let every = n(5).map(|ms| ms as f32 / 1000.0).or_else(|| Some(length? as f32 / count as f32))?;
        let url = base.replace("$L", &i.to_string()).replace("$N", f.get(6)?);
        let sigh = f.get(7)?;
        let url = format!("{url}{}sigh={sigh}", if url.contains('?') { '&' } else { '?' });
        (url.starts_with("https://") || cfg!(debug_assertions)).then_some(Self { url, count, cols, rows, every, shape: w as f32 / h as f32 })
    }

    /// The sheet with what's at `secs`, which of its pictures that is, and how they lie on it;
    /// and how far it is to the next one, 0 to 1.
    pub fn place(&self, secs: f32) -> (String, u32, [u32; 2], f32) {
        let at = (secs / self.every).max(0.0);
        let n = (at as u32).min(self.count - 1);
        let on_sheet = self.cols * self.rows;
        let sheet = n / on_sheet;
        let rows = if (sheet + 1) * on_sheet > self.count { (self.count - sheet * on_sheet).div_ceil(self.cols) } else { self.rows };
        (self.url.replace("$M", &sheet.to_string()), n % on_sheet, [self.cols, rows], (at - n as f32).clamp(0.0, 1.0))
    }

    pub fn every(&self) -> f32 {
        self.every
    }

    pub fn at(&self, secs: f32) -> Shot {
        let n = ((secs / self.every).max(0.0) as u32).min(self.count - 1);
        let on_sheet = self.cols * self.rows;
        let (sheet, n) = (n / on_sheet, n % on_sheet);
        // The last sheet has only the rows it needs.
        let rows = if (sheet + 1) * on_sheet > self.count { (self.count - sheet * on_sheet).div_ceil(self.cols) } else { self.rows };
        let (x, y) = ((n % self.cols) as f32, (n / self.cols) as f32);
        let (w, h) = (1.0 / self.cols as f32, 1.0 / rows as f32);
        (self.url.replace("$M", &sheet.to_string()), [x * w, y * h, (x + 1.0) * w, (y + 1.0) * h])
    }
}

// ------------------------------------------------------------------ SponsorBlock

/// The kinds of parts that can be skipped, as SponsorBlock names them.
pub const KINDS: [&str; 5] = ["sponsor", "selfpromo", "interaction", "intro", "outro"];

/// A part marked by SponsorBlock's users: seconds, and its place in [`KINDS`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub start: f32,
    pub end: f32,
    pub kind: usize,
}

/// `id`'s parts. Asked for by the start of the id's hash, as SponsorBlock's own extension
/// does: it isn't told which video plays.
pub async fn parts(http: &reqwest::Client, id: &str) -> anyhow::Result<Vec<Part>> {
    let hash = Sha256::digest(id.as_bytes());
    let kinds = serde_json::to_string(&KINDS)?;
    let url = url::Url::parse_with_params(&format!("{}/api/skipSegments/{:02x}{:02x}", crate::yt::host("https://sponsor.ajay.app"), hash[0], hash[1]), [("categories", kinds.as_str()), ("actionType", "skip")])?;
    let resp = http.get(url).timeout(std::time::Duration::from_secs(10)).send().await?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(Vec::new());
    }
    Ok(read_parts(&resp.error_for_status()?.json().await?, id))
}

fn read_parts(v: &Value, id: &str) -> Vec<Part> {
    let mine = v.as_array().into_iter().flatten().filter(|v| v["videoID"] == id);
    let mut out: Vec<Part> = mine
        .flat_map(|v| v["segments"].as_array().into_iter().flatten())
        .filter(|s| s["actionType"] == "skip")
        .filter_map(|s| {
            let kind = KINDS.iter().position(|k| s["category"] == *k)?;
            Some(Part { start: s["segment"][0].as_f64()? as f32, end: s["segment"][1].as_f64()? as f32, kind })
        })
        .filter(|p| p.end > p.start + 0.5)
        .collect();
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    out
}

/// The part playback has just run into, going from `before` to `at`: not one that's been
/// jumped into, which somebody wants to see.
pub fn ran_into(parts: &[Part], kinds: [bool; KINDS.len()], before: f32, at: f32) -> Option<Part> {
    parts.iter().copied().find(|p| kinds[p.kind] && before < p.start.max(0.01) && at >= p.start && at < p.end - 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn subtitles_in_the_language_wanted_written_before_made() {
        let answer = json!({"captions": {"playerCaptionsTracklistRenderer": {"captionTracks": [
            {"languageCode": "hi", "name": {"simpleText": "Hindi"}, "baseUrl": "https://www.youtube.com/a"},
            {"languageCode": "en", "kind": "asr", "name": {"runs": [{"text": "English (auto-generated)"}]}, "baseUrl": "https://www.youtube.com/b"},
            {"languageCode": "en-GB", "name": {"simpleText": "English (UK)"}, "baseUrl": "https://www.youtube.com/c"},
        ]}}});
        let t = tracks(&answer);
        assert_eq!(t.len(), 3);
        assert_eq!(track_for(&t, "en").unwrap().lang, "en-GB");
        assert_eq!(track_for(&t[..2], "en").unwrap().lang, "en");
        assert_eq!(track_for(&t, "hi-IN").unwrap().lang, "hi");
        assert_eq!(track_for(&t, "fr").unwrap().lang, "hi", "whatever there is, written first");
        assert!(track_for(&[], "en").is_none());
    }

    #[test]
    fn two_lines_at_most_show_while_they_are_said() {
        let l = read_lines(&json!({"events": [
            {"tStartMs": 0, "dDurationMs": 9000},
            {"tStartMs": 1000, "dDurationMs": 4000, "segs": [{"utf8": "one"}, {"utf8": " two"}]},
            {"tStartMs": 2500, "dDurationMs": 10, "aAppend": 1, "segs": [{"utf8": "\n"}]},
            {"tStartMs": 3000, "dDurationMs": 4000, "segs": [{"utf8": "three"}]},
            {"tStartMs": 4000, "dDurationMs": 4000, "segs": [{"utf8": "four"}]},
        ]}));
        assert_eq!(l.len(), 3);
        let at = |t| said(&l, t);
        assert_eq!(at(0.5), None);
        assert_eq!(at(1.5).as_deref(), Some("one two"));
        assert_eq!(at(3.5).as_deref(), Some("one two\nthree"));
        assert_eq!(at(4.5).as_deref(), Some("three\nfour"));
        assert_eq!(at(7.5).as_deref(), Some("four"));
        assert_eq!(at(9.0), None);
    }

    #[test]
    fn a_sheet_and_a_place_on_it() {
        let answer = json!({"storyboards": {"playerStoryboardSpecRenderer": {"spec": "https://i.ytimg.com/sb/x/storyboard3_L$L/$N.jpg?sqp=q|48#27#100#10#10#0#default#rs$a|160#90#57#5#5#10000#M$M#rs$b"}}});
        let b = Board::read(&answer, Some(600)).unwrap();
        let (url, uv) = b.at(65.0);
        assert_eq!(url, "https://i.ytimg.com/sb/x/storyboard3_L1/M0.jpg?sqp=q&sigh=rs$b");
        assert!((uv[0] - 0.2).abs() < 1e-5 && (uv[1] - 0.2).abs() < 1e-5);
        // The last sheet has 7 of them: two rows.
        let (url, uv) = b.at(9999.0);
        assert!(url.contains("/M2.jpg"));
        assert!((uv[0] - 0.2).abs() < 1e-5 && (uv[1] - 0.5).abs() < 1e-5 && (uv[3] - 1.0).abs() < 1e-5);
        assert_eq!(Board::read(&json!({}), Some(1)), None);
    }

    #[test]
    fn a_part_is_skipped_when_run_into_not_when_jumped_into() {
        let answer = json!([
            {"videoID": "other", "segments": [{"category": "sponsor", "actionType": "skip", "segment": [1, 9]}]},
            {"videoID": "me", "segments": [
                {"category": "sponsor", "actionType": "skip", "segment": [30.5, 60]},
                {"category": "intro", "actionType": "skip", "segment": [0, 5]},
                {"category": "sponsor", "actionType": "mute", "segment": [70, 80]},
            ]},
        ]);
        let p = read_parts(&answer, "me");
        assert_eq!(p.len(), 2);
        let all = [true; 5];
        assert_eq!(ran_into(&p, all, -1.0, 0.0).map(|p| p.kind), Some(3), "from the start");
        assert_eq!(ran_into(&p, all, 30.4, 30.6).map(|p| p.end), Some(60.0));
        assert_eq!(ran_into(&p, all, 40.0, 40.1), None, "jumped into");
        assert_eq!(ran_into(&p, [false; 5], 30.4, 30.6), None, "not wanted");
    }
}

//! Videos saved as files: which qualities there are, the download itself, and the list of them.
//!
//! YouTube sends the picture and the sound as two files, which `mp4.rs` joins. Some networks are
//! refused those files partway; there the same video is put together from its HLS pieces, as the
//! player gets it. What's come so far is kept in the data folder, so a download that stopped
//! goes on from there.

use std::collections::HashMap;
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{Context as _, ensure};
use futures_util::StreamExt as _;
use futures_util::future::AbortHandle;

use crate::backend::Backend;
use crate::model::Video;
use crate::mp4;
use crate::yt::{self, Codec, File};

const LIST: &str = "downloads.json";
/// Asked for at a time: a whole file asked for at once is sent no faster than it plays.
/// Small enough that stopping loses little.
const PIECE: u64 = 2 << 20;
const AT_ONCE: usize = 4;
/// Downloads at a time; the others wait.
const TURNS: usize = 2;
const TRIES: u32 = 6;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Want {
    /// The best there is.
    Full,
    /// This many lines, or the most under it.
    Lines(u32),
    Sound,
}

/// A quality a video can be saved in.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    pub want: Want,
    /// "2160p60".
    pub name: String,
    /// How large the file gets, if that's known.
    pub bytes: Option<u64>,
    /// H.264, which everything plays.
    pub plain: bool,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum State {
    Waiting,
    Going,
    /// The picture and the sound are being put together.
    Joining,
    Done,
    Stopped,
    Failed(String),
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Item {
    pub key: u64,
    pub video: Video,
    pub want: Want,
    pub state: State,
    /// The quality it comes in, once that's known.
    #[serde(default)]
    pub quality: String,
    /// The folder it goes in, and the file once it's there.
    pub dir: PathBuf,
    #[serde(default)]
    pub file: Option<PathBuf>,
    /// The file's size, once it's there.
    #[serde(default)]
    pub bytes: u64,
    /// From 0 to 1, and bytes a second.
    #[serde(skip)]
    pub part: f32,
    #[serde(skip)]
    pub rate: f32,
}

impl Item {
    pub fn busy(&self) -> bool {
        matches!(self.state, State::Waiting | State::Going | State::Joining)
    }
}

#[derive(Default)]
struct Inner {
    items: Vec<Item>,
    /// How to stop the ones under way.
    stops: HashMap<u64, (AbortHandle, Arc<AtomicBool>)>,
    /// What to say of them.
    news: Vec<String>,
}

#[derive(Clone)]
pub struct Downloads {
    backend: Backend,
    inner: Arc<Mutex<Inner>>,
    turns: Arc<tokio::sync::Semaphore>,
    /// Where what's come so far is.
    parts: PathBuf,
}

/// YouTube refused the file (HTTP 403).
#[derive(Debug)]
struct Refused;

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("YouTube refused the file (403)")
    }
}

impl std::error::Error for Refused {}

// ------------------------------------------------------------------------------ which files

/// Of two as large: the smoother one, then without HDR, which most screens show grey, then the
/// one more apps play.
fn worth(f: &File) -> (u32, u32, bool, Codec) {
    (f.lines, f.fps, !f.hdr, f.codec)
}

fn picture(files: &[File], want: Want) -> Option<&File> {
    let most = if let Want::Lines(l) = want { l } else { u32::MAX };
    let all = || files.iter().filter(|f| f.codec != Codec::Aac);
    all().filter(|f| f.lines <= most).max_by_key(|f| worth(f)).or_else(|| all().min_by_key(|f| f.lines))
}

fn sound(files: &[File]) -> Option<&File> {
    files.iter().filter(|f| f.codec == Codec::Aac).max_by_key(|f| (f.original, f.bitrate))
}

fn name(lines: u32, fps: u32) -> String {
    if fps > 30 { format!("{lines}p{fps}") } else { format!("{lines}p") }
}

/// What `files` can be saved as, the best first, and the sound alone last. Without files, what
/// the player has: `sizes`.
pub fn offers(files: &[File], sizes: &[yt::Quality]) -> Vec<Offer> {
    let sound = sound(files);
    let mut lines: Vec<u32> = files.iter().filter(|f| f.codec != Codec::Aac).map(|f| f.lines).collect();
    lines.sort_unstable_by(|a, b| b.cmp(a));
    lines.dedup();
    let with = |f: &File| f.bytes + sound.map_or(0, |s| s.bytes);
    let mut all: Vec<Offer> = lines.into_iter().filter_map(|l| picture(files, Want::Lines(l))).map(|f| Offer { want: Want::Lines(f.lines), name: name(f.lines, f.fps), bytes: Some(with(f)), plain: f.codec == Codec::H264 }).collect();
    if all.is_empty() || sound.is_none() {
        all = sizes.iter().map(|q| Offer { want: Want::Lines(q.lines), name: name(q.lines, 0), bytes: None, plain: q.lines <= 1080 }).collect();
    }
    if let Some(best) = all.first_mut() {
        best.want = Want::Full;
        all.push(Offer { want: Want::Sound, name: String::new(), bytes: sound.map(|s| s.bytes), plain: true });
    }
    all
}

/// A size in an HLS stream's list.
#[derive(Debug, PartialEq)]
struct Variant {
    url: String,
    lines: u32,
    size: (u16, u16),
    fps: u32,
    codec: Codec,
    rate: u64,
    sounds: String,
}

/// `name`'s value in an HLS tag, which may be quoted.
pub fn attr<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = line.split_once(':')?.1;
    loop {
        let (key, v) = rest.split_once('=')?;
        let (value, next) = match v.strip_prefix('"') {
            Some(q) => q.split_once('"')?,
            None => v.find(',').map_or((v, ""), |i| v.split_at(i)),
        };
        if key.trim() == name {
            return Some(value);
        }
        rest = next.trim_start_matches(',');
    }
}

fn variants(list: &str) -> Vec<Variant> {
    let mut lines = list.lines().map(str::trim);
    let mut all = Vec::new();
    while let Some(l) = lines.next() {
        if !l.starts_with("#EXT-X-STREAM-INF:") {
            continue;
        }
        let Some(url) = lines.next().filter(|u| !u.is_empty() && !u.starts_with('#')) else { continue };
        let Some((w, h)) = attr(l, "RESOLUTION").and_then(|r| r.split_once('x')).and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))) else { continue };
        let codec = match attr(l, "CODECS").unwrap_or_default() {
            c if c.contains("avc1") => Codec::H264,
            c if c.contains("vp09") => Codec::Vp9,
            c if c.contains("av01") => Codec::Av1,
            _ => continue,
        };
        all.push(Variant {
            url: url.to_owned(),
            lines: yt::lines(u32::from(w), u32::from(h)),
            size: (w, h),
            fps: attr(l, "FRAME-RATE").and_then(|f| f.parse::<f64>().ok()).map_or(0, |f| f.round() as u32),
            codec,
            rate: attr(l, "BANDWIDTH").and_then(|b| b.parse().ok()).unwrap_or(0),
            sounds: attr(l, "AUDIO").unwrap_or_default().to_owned(),
        });
    }
    all
}

fn variant(all: Vec<Variant>, want: Want) -> Option<Variant> {
    let most = if let Want::Lines(l) = want { l } else { u32::MAX };
    let least = all.iter().map(|v| v.lines).min()?;
    // For the sound alone the smallest will do: it's only asked which sounds go with it.
    let most = if want == Want::Sound { least } else { most.max(least) };
    all.into_iter().filter(|v| v.lines <= most).max_by_key(|v| (v.lines, v.fps, v.codec, v.rate))
}

/// The sound that goes with a size: the one in `track`, or the first.
fn sounds(list: &str, group: &str, track: Option<&str>) -> Option<String> {
    let all = || list.lines().filter(|l| l.starts_with("#EXT-X-MEDIA:") && attr(l, "TYPE") == Some("AUDIO") && attr(l, "GROUP-ID") == Some(group) && attr(l, "URI").is_some());
    let own = track.and_then(|t| all().find(|l| attr(l, "YT-EXT-AUDIO-CONTENT-ID") == Some(t)));
    own.or_else(|| all().find(|l| attr(l, "DEFAULT") == Some("YES"))).or_else(|| all().next()).and_then(|l| attr(l, "URI")).map(str::to_owned)
}

/// The pieces a stream is made of, and what goes before them.
fn pieces(list: &str, base: &url::Url) -> anyhow::Result<(Option<url::Url>, Vec<url::Url>)> {
    ensure!(list.lines().any(|l| l.trim() == "#EXT-X-ENDLIST"), "it isn't over yet");
    ensure!(!list.contains("#EXT-X-BYTERANGE") && !list.lines().any(|l| l.starts_with("#EXT-X-KEY:") && attr(l, "METHOD") != Some("NONE")), "HLS of a kind that isn't known");
    let map = list.lines().find(|l| l.starts_with("#EXT-X-MAP:")).and_then(|l| attr(l, "URI"));
    let all = list.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(|l| base.join(l)).collect::<Result<Vec<_>, _>>()?;
    ensure!(!all.is_empty(), "no pieces");
    Ok((map.map(|m| base.join(m)).transpose()?, all))
}

// ------------------------------------------------------------------------------- the file's name

/// `title` as part of a file's name anywhere: no slashes and the like, and not too long.
fn tidy(title: &str) -> String {
    let mut s = String::new();
    for c in title.chars() {
        let c = if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { ' ' } else { c };
        if !(c == ' ' && s.ends_with(' ')) && s.len() + c.len_utf8() <= 180 {
            s.push(c);
        }
    }
    let s = s.trim_matches([' ', '.']);
    if s.is_empty() { "Video".to_owned() } else { s.to_owned() }
}

/// `name` in `dir`, with a number if there's one by that name already.
fn free(dir: &Path, name: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{name}.{ext}"));
    std::iter::once(first).chain((2..).map(|n| dir.join(format!("{name} {n}.{ext}")))).find(|p| !p.exists()).unwrap()
}

// ------------------------------------------------------------------------------ the list

impl Downloads {
    pub fn load(backend: &Backend) -> Self {
        let dir = backend.data_dir();
        let mut items: Vec<Item> = std::fs::read_to_string(dir.join(LIST)).ok().and_then(|t| serde_json::from_str(&t).map_err(|e| log::warn!("downloads: {e}")).ok()).unwrap_or_default();
        for i in &mut items {
            // The app was closed meanwhile.
            if i.busy() {
                i.state = State::Stopped;
            }
        }
        let all = Self { backend: backend.clone(), inner: Arc::new(Mutex::new(Inner { items, ..Default::default() })), turns: Arc::new(tokio::sync::Semaphore::new(TURNS)), parts: dir.join("downloads") };
        all.sweep();
        all
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Lets go of what came of videos not to be gone on with.
    fn sweep(&self) {
        let keep: Vec<String> = self.lock().items.iter().filter(|i| i.state != State::Done).map(|i| format!("{}-", i.video.id)).collect();
        for f in std::fs::read_dir(&self.parts).into_iter().flatten().flatten() {
            let name = f.file_name();
            let name = name.to_string_lossy();
            if name.ends_with(".part") && !keep.iter().any(|k| name.starts_with(k.as_str())) {
                let _ = std::fs::remove_file(f.path());
            }
        }
    }

    fn save(&self, inner: &Inner) {
        let text = serde_json::to_string(&inner.items).unwrap_or_default();
        if let Err(e) = crate::library::replace(&self.backend.data_dir().join(LIST), &text) {
            log::warn!("downloads: {e}");
        }
    }

    /// All of them, the latest first.
    pub fn items(&self) -> Vec<Item> {
        self.lock().items.clone()
    }

    /// How many are under way, and how far they are together.
    pub fn going(&self) -> Option<(usize, f32)> {
        let inner = self.lock();
        let (n, sum) = inner.items.iter().filter(|i| i.busy()).fold((0, 0.0), |(n, sum), i| (n + 1, sum + i.part));
        (n > 0).then(|| (n, sum / n as f32))
    }

    pub fn news(&self) -> Vec<String> {
        std::mem::take(&mut self.lock().news)
    }

    /// Whether it wasn't on its way already.
    pub fn start(&self, video: Video, want: Want, dir: PathBuf) -> bool {
        let key = {
            let mut inner = self.lock();
            if inner.items.iter().any(|i| i.busy() && i.video.id == video.id && i.want == want) {
                return false;
            }
            let key = inner.items.iter().map(|i| i.key).max().unwrap_or(0) + 1;
            inner.items.insert(0, Item { key, video, want, state: State::Waiting, quality: String::new(), dir, file: None, bytes: 0, part: 0.0, rate: 0.0 });
            key
        };
        self.go(key);
        true
    }

    /// Goes on with one that stopped or failed.
    pub fn go(&self, key: u64) {
        let Some(item) = self.change(key, |i| {
            i.state = State::Waiting;
            i.rate = 0.0;
        }) else { return };
        let (me, stop) = (self.clone(), Arc::new(AtomicBool::new(false)));
        let told = stop.clone();
        let (work, handle) = futures_util::future::abortable(async move {
            let _turn = me.turns.acquire().await;
            me.change(key, |i| i.state = State::Going);
            let job = Job { all: &me, key, video: item.video, want: item.want, dir: item.dir, stop: told, began: Instant::now() };
            match job.run().await {
                Ok(file) => {
                    let bytes = std::fs::metadata(&file).map_or(0, |m| m.len());
                    if let Some(i) = me.change(key, |i| (i.state, i.part, i.bytes, i.file) = (State::Done, 1.0, bytes, Some(file))) {
                        me.lock().news.push(crate::tr!("download-done", title = i.video.title));
                    }
                    me.sweep();
                }
                Err(e) => {
                    let why = crate::backend::said("download", &e);
                    me.change(key, |i| i.state = State::Failed(why));
                }
            }
            me.lock().stops.remove(&key);
            me.backend.wake();
        });
        self.lock().stops.insert(key, (handle, stop));
        self.backend.spawn(async move {
            let _ = work.await;
        });
    }

    pub fn stop(&self, key: u64) {
        if let Some((task, joining)) = self.lock().stops.remove(&key) {
            joining.store(true, Ordering::Relaxed);
            task.abort();
        }
        self.change(key, |i| i.state = State::Stopped);
    }

    /// Off the list, and what came of it so far with it. A finished file stays.
    pub fn forget(&self, key: u64) {
        self.stop(key);
        let mut inner = self.lock();
        inner.items.retain(|i| i.key != key);
        self.save(&inner);
        drop(inner);
        self.sweep();
    }

    /// Changes one, keeps the list, and says how it is now.
    fn change(&self, key: u64, f: impl FnOnce(&mut Item)) -> Option<Item> {
        let mut inner = self.lock();
        let item = inner.items.iter_mut().find(|i| i.key == key)?;
        f(item);
        let now = item.clone();
        self.save(&inner);
        Some(now)
    }
}

// ------------------------------------------------------------------------------ one of them

struct Job<'a> {
    all: &'a Downloads,
    key: u64,
    video: Video,
    want: Want,
    dir: PathBuf,
    stop: Arc<AtomicBool>,
    began: Instant,
}

/// How far a download is, told on the way.
struct Meter<'a> {
    job: &'a Job<'a>,
    count: Mutex<Count>,
    total: u64,
}

struct Count {
    /// Of `total`, and bytes since `since`.
    done: u64,
    fresh: u64,
    since: Instant,
}

impl Meter<'_> {
    fn add(&self, done: u64, bytes: u64) {
        let mut c = self.count.lock().unwrap();
        c.done += done;
        c.fresh += bytes;
        let secs = c.since.elapsed().as_secs_f32();
        if secs < 0.3 {
            return;
        }
        let (part, rate) = ((c.done as f64 / self.total.max(1) as f64) as f32, c.fresh as f32 / secs);
        (c.fresh, c.since) = (0, Instant::now());
        drop(c);
        // Not written down each time.
        if let Some(i) = self.job.all.lock().items.iter_mut().find(|i| i.key == self.job.key) {
            i.part = part.min(1.0);
            i.rate = if i.rate > 0.0 { i.rate * 0.8 + rate * 0.2 } else { rate };
        }
        self.job.all.backend.wake();
    }
}

impl Job<'_> {
    fn meter(&self, done: u64, total: u64) -> Meter<'_> {
        Meter { job: self, count: Mutex::new(Count { done, fresh: 0, since: Instant::now() }), total }
    }

    fn part(&self, what: &str) -> PathBuf {
        self.all.parts.join(format!("{}-{what}.part", self.video.id))
    }

    async fn run(&self) -> anyhow::Result<PathBuf> {
        std::fs::create_dir_all(&self.all.parts)?;
        std::fs::create_dir_all(&self.dir)?;
        let mut again = false;
        loop {
            let s = self.all.backend.video(&self.video.id).await?;
            ensure!(!s.video.live, "{}", crate::tr!("download-live"));
            match self.files(&s).await {
                Err(e) if e.is::<Refused>() && !again => {
                    // A link lasts a few hours, and a fresh one often does it.
                    again = true;
                    self.all.backend.stale(&self.video.id);
                }
                Err(e) if e.is::<Refused>() => {
                    log::warn!("download: files are refused here; HLS from now on");
                    return self.hls(&s).await;
                }
                other => return other,
            }
        }
    }

    /// From the picture's file and the sound's.
    async fn files(&self, s: &yt::Stream) -> anyhow::Result<PathBuf> {
        let Some(sound) = sound(&s.files) else { return Err(Refused.into()) };
        let mut wanted = Vec::new();
        if self.want != Want::Sound {
            let Some(p) = picture(&s.files, self.want) else { return Err(Refused.into()) };
            wanted.push(p);
        }
        let quality = wanted.first().map_or(String::new(), |p| name(p.lines, p.fps));
        wanted.push(sound);
        self.all.change(self.key, |i| i.quality = quality.clone());
        let parts: Vec<PathBuf> = wanted.iter().map(|f| self.part(&format!("{}-{}", f.itag, f.bytes))).collect();
        let had: u64 = parts.iter().zip(&wanted).map(|(p, f)| kept(p, f.bytes)).sum();
        let meter = self.meter(had, wanted.iter().map(|f| f.bytes).sum());
        for (f, path) in wanted.iter().zip(&parts) {
            self.fetch(f, path, &meter).await?;
        }
        let webm: Vec<bool> = wanted.iter().map(|f| f.webm).collect();
        self.join(s, &quality, parts, move |maps| maps.iter().zip(&webm).map(|(m, webm)| if *webm { mp4::read_webm(m) } else { mp4::read_mp4(m) }).collect()).await
    }

    /// All of `f` into `path`, after what's there.
    async fn fetch(&self, f: &File, path: &Path, meter: &Meter<'_>) -> anyhow::Result<()> {
        let from = kept(path, f.bytes);
        let mut out = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
        out.set_len(from)?;
        let starts = (from..f.bytes).step_by(PIECE as usize);
        let mut all = futures_util::stream::iter(starts.map(|at| self.piece(&f.url, at, (at + PIECE).min(f.bytes), meter))).buffered(AT_ONCE);
        while let Some(data) = all.next().await {
            out.write_all(&data?)?;
        }
        Ok(())
    }

    /// The bytes from `from` up to `to`.
    async fn piece(&self, url: &str, from: u64, to: u64, meter: &Meter<'_>) -> anyhow::Result<Vec<u8>> {
        let (mut got, mut tries) = (Vec::with_capacity((to - from) as usize), 0);
        loop {
            let at = from + got.len() as u64;
            if at >= to {
                got.truncate((to - from) as usize);
                return Ok(got);
            }
            let had = got.len();
            let e = match self.some(&format!("{url}&range={at}-{}", to - 1), &mut got, |n| meter.add(n, n)).await {
                Ok(()) if got.len() > had => continue,
                Ok(()) => anyhow::anyhow!("it ended early"),
                Err(e) => e,
            };
            // Only one that got nothing counts.
            tries = if got.len() > had { 1 } else { tries + 1 };
            wait_or(e, tries).await?;
        }
    }

    /// Adds what's at `url` to `got`, as it comes.
    async fn some(&self, url: &str, got: &mut Vec<u8>, tell: impl Fn(u64)) -> anyhow::Result<()> {
        let mut resp = self.all.backend.http().get(url).header("User-Agent", yt::UA).send().await.map_err(reqwest::Error::without_url)?;
        if resp.status() == reqwest::StatusCode::FORBIDDEN {
            return Err(Refused.into());
        }
        resp = resp.error_for_status().map_err(reqwest::Error::without_url)?;
        while let Some(c) = resp.chunk().await.map_err(reqwest::Error::without_url)? {
            got.extend_from_slice(&c);
            tell(c.len() as u64);
        }
        Ok(())
    }

    async fn whole(&self, url: &str, tell: impl Fn(u64)) -> anyhow::Result<Vec<u8>> {
        let mut tries = 0;
        loop {
            let mut got = Vec::new();
            match self.some(url, &mut got, &tell).await {
                Ok(()) => return Ok(got),
                Err(e) => {
                    tries += 1;
                    wait_or(e, tries).await?;
                }
            }
        }
    }

    /// From the pieces the player gets.
    async fn hls(&self, s: &yt::Stream) -> anyhow::Result<PathBuf> {
        let base = url::Url::parse(&s.hls)?;
        let list = String::from_utf8_lossy(&self.whole(&s.hls, |_| {}).await?).into_owned();
        let v = variant(variants(&list), self.want).context("no such quality")?;
        let sound = sounds(&list, &v.sounds, sound(&s.files).and_then(|f| f.track.as_deref())).context("no sound")?;
        let only = self.want == Want::Sound;
        let quality = if only { String::new() } else { name(v.lines, v.fps) };
        if !only && picture(&s.files, self.want).is_some_and(|f| f.lines > v.lines) {
            self.all.lock().news.push(crate::tr!("download-lower", quality = quality.as_str()));
        }
        self.all.change(self.key, |i| i.quality = quality.clone());
        let mut streams = Vec::new();
        for (url, size) in [(v.url, v.size), (sound, (0, 0))].into_iter().skip(usize::from(only)) {
            let at = base.join(&url)?;
            let list = self.whole(at.as_str(), |_| {}).await?;
            streams.push((pieces(&String::from_utf8_lossy(&list), &at)?, size));
        }
        let meter = self.meter(0, streams.iter().map(|((_, p), _)| p.len() as u64).sum());
        let (mut parts, mut tracks) = (Vec::new(), Vec::new());
        for (i, ((map, all), size)) in streams.into_iter().enumerate() {
            let path = self.part(&format!("hls{i}"));
            let mut out = BufWriter::new(std::fs::File::create(&path)?);
            let mut coming = futures_util::stream::iter(all.into_iter().map(|u| async move { self.whole(u.as_str(), |_| {}).await })).buffered(AT_ONCE);
            if let Some(map) = map {
                // One MP4, cut up.
                out.write_all(&self.whole(map.as_str(), |_| {}).await?)?;
                while let Some(data) = coming.next().await {
                    let data = data?;
                    out.write_all(&data)?;
                    meter.add(1, data.len() as u64);
                }
                out.flush()?;
                tracks.push(None);
            } else {
                let mut p = mp4::Pieces::new(out, size);
                while let Some(data) = coming.next().await {
                    let data = data?;
                    p.add(&data)?;
                    meter.add(1, data.len() as u64);
                }
                tracks.push(Some(p.done()?));
            }
            parts.push(path);
        }
        self.join(s, &quality, parts, move |maps| maps.iter().zip(tracks).map(|(m, t)| t.map_or_else(|| mp4::read_mp4(m), Ok)).collect()).await
    }

    /// Puts `parts` together in the folder they're wanted in.
    async fn join(&self, s: &yt::Stream, quality: &str, parts: Vec<PathBuf>, read: impl FnOnce(&[memmap2::Mmap]) -> anyhow::Result<Vec<mp4::Track>> + Send + 'static) -> anyhow::Result<PathBuf> {
        self.all.change(self.key, |i| (i.state, i.rate) = (State::Joining, 0.0));
        self.all.backend.wake();
        let title = if s.video.title.is_empty() { self.video.title.clone() } else { s.video.title.clone() };
        let (channel, link) = (s.video.channel.clone(), crate::link::watch_url(&self.video.id));
        let (name, ext) = if self.want == Want::Sound { (tidy(&title), "m4a") } else { (format!("{} ({quality})", tidy(&title)), "mp4") };
        let (dir, stop, key, began) = (self.dir.clone(), self.stop.clone(), self.key, self.began);
        tokio::task::spawn_blocking(move || {
            let mut files = parts.iter().map(std::fs::File::open).collect::<Result<Vec<_>, _>>()?;
            // SAFETY: only this download writes to them, and it's done with that.
            let maps = files.iter().map(|f| unsafe { memmap2::Mmap::map(f) }).collect::<Result<Vec<_>, _>>()?;
            let tracks = read(&maps).inspect_err(|_| {
                // Whatever's wrong with them, they'd be as wrong the next time.
                parts.iter().for_each(|p| drop(std::fs::remove_file(p)));
            })?;
            drop(maps);
            // Beside where it goes, under a name of its own until it's whole.
            let draft = dir.join(format!(".damru-{key}-{}.part", Instant::now().duration_since(began).as_nanos()));
            let written = std::fs::File::create(&draft).map_err(anyhow::Error::from).and_then(|f| {
                let mut out = BufWriter::with_capacity(1 << 20, f);
                mp4::write(&tracks, &mut files, &mp4::Tags { title: &title, channel: &channel, link: &link }, &mut out, &mut |_| !stop.load(Ordering::Relaxed))
            });
            let done = written.and_then(|whole| {
                ensure!(whole, "stopped");
                let to = free(&dir, &name, ext);
                std::fs::rename(&draft, &to)?;
                Ok(to)
            });
            if done.is_err() {
                let _ = std::fs::remove_file(&draft);
            }
            done
        })
        .await?
    }
}

/// How much of a file of `bytes` is at `path` already: none of it, if that can't be right.
fn kept(path: &Path, bytes: u64) -> u64 {
    std::fs::metadata(path).map_or(0, |m| m.len()).min(bytes + 1) % (bytes + 1)
}

/// Waits a little before another try, longer each time, or gives up with `e`.
async fn wait_or(e: anyhow::Error, tries: u32) -> anyhow::Result<()> {
    if e.is::<Refused>() || tries >= TRIES {
        return Err(e);
    }
    log::debug!("download: {e:#}; again");
    tokio::time::sleep(Duration::from_millis(500 << tries)).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(itag: u32, lines: u32, fps: u32, codec: Codec, hdr: bool) -> File {
        File { itag, url: String::new(), bytes: u64::from(itag), lines, fps, codec, hdr, webm: codec == Codec::Vp9, original: itag != 141, bitrate: itag, track: None }
    }

    #[test]
    fn full_quality_is_the_largest_and_each_size_is_offered_once() {
        let files = [file(140, 0, 0, Codec::Aac, false), file(141, 0, 0, Codec::Aac, false), file(299, 1080, 60, Codec::H264, false), file(303, 1080, 60, Codec::Vp9, false), file(137, 1080, 30, Codec::H264, false), file(337, 2160, 60, Codec::Vp9, true), file(315, 2160, 60, Codec::Vp9, false), file(401, 2160, 60, Codec::Av1, false), file(136, 720, 30, Codec::H264, false)];
        // The video's own language, whatever the others' quality.
        assert_eq!(sound(&files).unwrap().itag, 140);
        let itag = |w| picture(&files, w).unwrap().itag;
        assert_eq!([itag(Want::Full), itag(Want::Lines(1440)), itag(Want::Lines(720)), itag(Want::Lines(144))], [315, 299, 136, 136]);
        let all = offers(&files, &[]);
        assert_eq!(all.iter().map(|o| (o.want, o.name.as_str(), o.bytes, o.plain)).collect::<Vec<_>>(), [(Want::Full, "2160p60", Some(455), false), (Want::Lines(1080), "1080p60", Some(439), true), (Want::Lines(720), "720p", Some(276), true), (Want::Sound, "", Some(140), true)]);
        // Only the player's list.
        assert_eq!(offers(&[], &[yt::Quality { lines: 1080, width: 1920, height: 1080 }]).len(), 2);
        assert!(offers(&[], &[]).is_empty());
    }

    #[test]
    fn an_hls_list_is_read() {
        let list = "#EXTM3U\n#EXT-X-MEDIA:URI=\"https://a/dub\",TYPE=AUDIO,GROUP-ID=\"234\",NAME=\"A, b\",YT-EXT-AUDIO-CONTENT-ID=\"ar.1\"\n#EXT-X-MEDIA:URI=\"https://a/own\",TYPE=AUDIO,GROUP-ID=\"234\",YT-EXT-AUDIO-CONTENT-ID=\"en.4\"\n#EXT-X-STREAM-INF:BANDWIDTH=9,CODECS=\"avc1.64,mp4a.40.2\",RESOLUTION=1920x1080,FRAME-RATE=60,AUDIO=\"234\"\nhttps://v/1080\n#EXT-X-STREAM-INF:BANDWIDTH=9,CODECS=\"vp09.00,mp4a.40.2\",RESOLUTION=3840x2160,FRAME-RATE=60,AUDIO=\"234\"\nhttps://v/2160\n#EXT-X-STREAM-INF:BANDWIDTH=9,CODECS=\"vp09.00,mp4a.40.2\",RESOLUTION=1920x1080,FRAME-RATE=60,AUDIO=\"234\"\nhttps://v/1080v\n";
        let url = |w| variant(variants(list), w).unwrap().url;
        assert_eq!([url(Want::Full), url(Want::Lines(1080)), url(Want::Lines(240))], ["https://v/2160", "https://v/1080", "https://v/1080"]);
        assert_eq!(sounds(list, "234", Some("en.4")).as_deref(), Some("https://a/own"));
        assert_eq!(sounds(list, "234", None).as_deref(), Some("https://a/dub"));
        let base = url::Url::parse("https://h/x/list.m3u8").unwrap();
        let (map, all) = pieces("#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:4,\n1.m4s\n#EXT-X-ENDLIST\n", &base).unwrap();
        assert_eq!((map.unwrap().as_str(), all[0].as_str()), ("https://h/x/init.mp4", "https://h/x/1.m4s"));
        assert!(pieces("#EXTM3U\n#EXTINF:4,\n1.ts\n", &base).is_err());
    }

    #[test]
    fn names_are_fit_for_a_file() {
        assert_eq!(tidy("AC/DC: \"Live\"?  "), "AC DC Live");
        assert_eq!(tidy("../.."), "Video");
        assert!(tidy(&"é".repeat(400)).len() <= 180);
    }

    #[test]
    fn a_part_that_cant_be_right_is_started_over() {
        let path = std::env::temp_dir().join(format!("flick-kept-{}", std::process::id()));
        std::fs::write(&path, [0; 10]).unwrap();
        assert_eq!([kept(&path, 30), kept(&path, 10), kept(&path, 9), kept(&path.join("no"), 9)], [10, 10, 0, 0]);
        std::fs::remove_file(path).unwrap();
    }
}

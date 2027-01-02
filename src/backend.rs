//! Network side: a small tokio runtime. The UI sends a [`Req`] and gets a [`Resp`] back on
//! its channel, woken for it.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crossbeam_channel::Sender;
use tokio::runtime::Runtime;

use crate::art::Art;
use crate::ui::Page;
use crate::account::{Edit, Playlist, Session, Viewing, Who};
use crate::{browse, comments, extras, yt};

/// How many channels are asked for their videos at a time.
const FEED_AT_ONCE: usize = 6;
/// How long a video's stream is kept ready, and how many are.
const READY_FOR: Duration = Duration::from_secs(20 * 60);
const READY: usize = 24;

pub enum Req {
    /// A video to play; `ask` numbers the request, so a late answer to an earlier one is told apart.
    Video { id: String, ask: u64 },
    /// The sizes the stream at `hls` comes in, for the request `ask`.
    Qualities { hls: String, ask: u64 },
    /// The words of a video's subtitles, for the request `ask`.
    Lines { track: extras::Track, ask: u64 },
    /// The parts of a video SponsorBlock has marked, for the request `ask`.
    Parts { id: String, ask: u64 },
    /// What the watch page says about a video, for the request `ask`.
    Details { id: String, ask: u64 },
    /// Some of the comments on `video`, or of the replies `to` one, for the request `ask`.
    Comments { token: String, to: Option<String>, video: String, ask: u64 },
    /// The newest videos of the channels `ids`; `all`: they're all that are followed.
    Feed { ids: Vec<String>, all: bool },
    /// A search's or a channel's videos; `more`: the next of them, and whose channel it is.
    List { page: Page, more: Option<String>, whose: Option<browse::Channel>, ask: u64 },
    /// `id`'s stream, for the player to load before it's asked for: the next Short all but surely
    /// is, and a video pointed at may be. `sizes`: with the list of those it comes in.
    Ahead { id: String, sizes: bool },
    /// What the search box may go on to, for what's typed in it.
    Suggest { typed: String },
    /// What these Shorts are called.
    Names { ids: Vec<String> },
    /// Some of the mix `id`, around `video`.
    Mix { id: String, video: String },
    /// What the video can be saved as.
    Offers { id: String },
    Account(AskAccount),
    /// The background and accent from the picture at `url` (`None`: there's none), for the video `key`.
    Art { key: String, url: Option<String> },
    /// The colours of the small pictures on the sheet at `url`, `lie` across and down.
    Colours { url: String, lie: [u32; 2] },
}

/// What's asked of the Google account.
pub enum AskAccount {
    /// Signed in the last time as `id`: whose account it is now.
    Load(String),
    /// Another of the accounts signed in is to be used.
    Switch(String),
    /// The sign-in window's cookies.
    SignIn(String),
    SignOut,
    /// Every channel subscribed to.
    Subscriptions,
    Subscribe { id: String, on: bool },
    Like { id: String, on: bool },
    /// All its playlists.
    Playlists,
    /// The ones a video can go in.
    PlaylistsFor(String),
    Edit(Edit),
    /// The video is being watched, for the viewing `ask`.
    Watch { id: String, ask: u64 },
    /// From, to and after how long, seconds; and whether it was left there.
    Seen { viewing: Viewing, at: [f32; 3], last: bool },
}

/// What came of it.
pub enum SaidAccount {
    Who(Result<Who, String>),
    /// YouTube doesn't take the sign-in any more.
    Expired,
    Subscriptions(Result<Vec<browse::Channel>, String>),
    /// A follow or a like YouTube wasn't told of, and why.
    NotTold(String),
    Playlists(Result<Vec<Playlist>, String>),
    PlaylistsFor(String, Result<Vec<Playlist>, String>),
    /// The change was made; a new playlist's id.
    Edited(Edit, Option<String>),
    Watching { ask: u64, viewing: Viewing },
}

pub enum Resp {
    /// `list`: the sizes it comes in, if they were asked for.
    Ahead { id: String, found: Option<Box<yt::Stream>>, list: Option<String> },
    Suggest { typed: String, found: Vec<String> },
    /// By id: the title, and whose it is.
    Names(Vec<(String, String, String)>),
    /// Its name and what's in it, asked for around `video`.
    Mix { id: String, video: String, found: Result<(String, Vec<crate::model::Video>), String> },
    Offers { id: String, found: Result<Vec<crate::downloads::Offer>, String> },
    Account(SaidAccount),
    Video { ask: u64, found: Result<yt::Stream, String> },
    Qualities { ask: u64, found: Vec<yt::Quality>, list: String },
    Lines { track: extras::Track, ask: u64, found: Option<Vec<extras::Line>> },
    Parts { ask: u64, found: Vec<extras::Part> },
    Details { ask: u64, found: Box<Result<browse::Details, String>> },
    Comments { token: String, to: Option<String>, ask: u64, found: Result<comments::Part, String> },
    Feed { all: bool, found: Vec<(String, Result<browse::Listing, String>)> },
    List { page: Page, ask: u64, found: Result<browse::Listing, String> },
    Art { key: String, art: Option<Art> },
    Colours { url: String, found: Vec<crate::art::Colours> },
}

#[derive(Clone)]
pub struct Backend {
    rt: Arc<Runtime>,
    tx: Sender<Resp>,
    wake: Arc<dyn Fn() + Send + Sync>,
    data_dir: PathBuf,
    /// The anonymous visitor ID the player calls carry, once asked for.
    visitor: Arc<tokio::sync::Mutex<Option<String>>>,
    session: Session,
    ready: Arc<Mutex<Vec<Ready>>>,
    care: Arc<Mutex<Care>>,
    /// The account's own feed of Shorts can't be had.
    shorts_plain: Arc<std::sync::atomic::AtomicBool>,
}

/// So YouTube isn't asked for more than it puts up with.
#[derive(Default)]
struct Care {
    /// When it last wanted proof that nobody's a bot.
    refused: Option<SystemTime>,
    /// When videos were got ready lately.
    warmed: Vec<SystemTime>,
}

/// Where the last refusal is kept, seconds since 1970, so opening the app again doesn't forget it.
const REFUSED: &str = "refused";

/// After a refusal nothing is got ready for this long, and nothing asked for at all for a moment.
const QUIET: Duration = Duration::from_secs(2 * 60 * 60);
const PAUSE: Duration = Duration::from_secs(15);
/// At most as many videos are got ready in this time.
const WARM: usize = 10;
const WARM_IN: Duration = Duration::from_secs(10 * 60);

impl Care {
    fn load(dir: &Path) -> Self {
        let kept = std::fs::read_to_string(dir.join(REFUSED)).ok().and_then(|s| s.trim().parse().ok());
        Self { refused: kept.and_then(|s| UNIX_EPOCH.checked_add(Duration::from_secs(s))), warmed: Vec::new() }
    }

    /// Only time ends it: one video let through doesn't mean the next ones are.
    fn refuse(&mut self, now: SystemTime, dir: &Path) {
        self.refused = Some(now);
        let secs = now.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        if let Err(e) = std::fs::write(dir.join(REFUSED), secs.to_string()) {
            log::warn!("refusal not kept: {e}");
        }
    }

    /// A time still to come, from a clock set back since, doesn't count.
    fn quiet(&self, now: SystemTime, long: Duration) -> bool {
        self.refused.is_some_and(|at| now.duration_since(at).is_ok_and(|d| d < long))
    }

    /// Whether one more may be got ready, which it's then counted as.
    fn may_warm(&mut self, now: SystemTime) -> bool {
        self.warmed.retain(|at| now.duration_since(*at).is_ok_and(|d| d < WARM_IN));
        let may = !self.quiet(now, QUIET) && self.warmed.len() < WARM;
        if may {
            self.warmed.push(now);
        }
        may
    }
}

/// A video's stream, asked for once however many want it.
struct Ready {
    id: String,
    since: Instant,
    stream: Arc<tokio::sync::OnceCell<yt::Stream>>,
    sizes: Arc<tokio::sync::OnceCell<(Vec<yt::Quality>, String)>>,
}

impl Backend {
    pub fn new(data_dir: PathBuf, tx: Sender<Resp>, wake: Arc<dyn Fn() + Send + Sync>) -> anyhow::Result<Self> {
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("net").enable_all().build()?;
        std::fs::create_dir_all(&data_dir)?;
        if crate::proxy::needs_relay()
            && let Err(e) = rt.block_on(crate::proxy::start_relay())
        {
            log::warn!("proxy relay: {e:#}");
        }
        let session = Session::new(&data_dir);
        let care = Arc::new(Mutex::new(Care::load(&data_dir)));
        let b = Self { rt: Arc::new(rt), tx, wake, data_dir, visitor: Default::default(), session, ready: Default::default(), care, shorts_plain: Default::default() };
        // The first video needs it, which is then a round trip sooner there.
        if !cfg!(test) {
            let early = b.clone();
            b.spawn(async move {
                if let Err(e) = early.visitor().await {
                    log::debug!("visitor: {e:#}");
                }
            });
        }
        Ok(b)
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    /// The shared client (see `proxy::http`).
    pub fn http(&self) -> reqwest::Client {
        crate::proxy::http()
    }

    pub fn spawn<F: Future<Output = ()> + Send + 'static>(&self, f: F) {
        self.rt.spawn(f);
    }

    /// The last word on what was watched, as the app closes: waited for, but not for long.
    pub fn say_last(&self, ask: AskAccount) {
        let _ = self.rt.block_on(async { tokio::time::timeout(Duration::from_millis(1500), self.account(ask)).await });
    }

    pub fn wake(&self) {
        (self.wake)()
    }

    pub fn request(&self, req: Req) {
        let b = self.clone();
        self.spawn(async move {
            let resp = match req {
                Req::Video { id, ask } => {
                    let found = b.video(&id).await.map_err(|e| said("video", &e));
                    Resp::Video { ask, found }
                }
                Req::Qualities { hls, ask } => {
                    let found = b.sizes(&hls).await.map_err(|e| said("qualities", &e)).unwrap_or_default();
                    Resp::Qualities { ask, found: found.0, list: found.1 }
                }
                Req::Lines { track, ask } => {
                    let found = extras::lines(&b.http(), &track).await.map_err(|e| said("subtitles", &e)).ok();
                    Resp::Lines { track, ask, found }
                }
                Req::Parts { id, ask } => Resp::Parts { ask, found: extras::parts(&b.http(), &id).await.map_err(|e| said("sponsorblock", &e)).unwrap_or_default() },
                Req::Details { id, ask } => {
                    let http = b.http();
                    // Signed in, it says what's liked and subscribed to as well.
                    let mine = if b.session.on() { b.session.details(&http, &id).await.map_err(|e| log::warn!("details, signed in: {e:#}")).ok() } else { None };
                    let found = match mine.filter(|d| !d.title.is_empty()) {
                        Some(d) => Ok(d),
                        None => browse::details(&http, &id).await.map_err(|e| said("details", &e)),
                    };
                    Resp::Details { ask, found: Box::new(found) }
                }
                Req::Colours { url, lie } => {
                    let found = b.colours(&url, lie).await.map_err(|e| log::debug!("colours: {e:#}")).unwrap_or_default();
                    Resp::Colours { url, found }
                }
                Req::Comments { token, to, video, ask } => {
                    let found = comments::get(&b.http(), &token, &video).await.map_err(|e| said("comments", &e));
                    Resp::Comments { token, to, ask, found }
                }
                Req::Feed { ids, all } => {
                    use futures_util::StreamExt as _;
                    let http = &b.http();
                    let each = ids.into_iter().map(|id| async move {
                        let found = browse::channel(http, &id, browse::Tab::Videos, None, None).await.map_err(|e| said("feed", &e));
                        (id, found)
                    });
                    Resp::Feed { all, found: futures_util::stream::iter(each).buffer_unordered(FEED_AT_ONCE).collect().await }
                }
                Req::List { page, more, whose, ask } => {
                    let (http, turn) = (b.http(), b.session.turn());
                    let found = match &page {
                        Page::Search(q, sift) => browse::search(&http, q, *sift, more.as_deref()).await,
                        Page::Shelf(shelf) => b.session.shelf(&http, *shelf, more.as_deref()).await,
                        Page::Online(id) => b.session.playlist(&http, id, more.as_deref()).await,
                        Page::Channel(key) => browse::channel(&http, key, browse::Tab::Videos, more.as_deref(), whose.as_ref()).await,
                        Page::ChannelShorts(key) => browse::channel(&http, key, browse::Tab::Shorts, more.as_deref(), whose.as_ref()).await,
                        Page::ChannelLive(key) => browse::channel(&http, key, browse::Tab::Live, more.as_deref(), whose.as_ref()).await,
                        Page::ChannelPlaylists(key) => browse::channel(&http, key, browse::Tab::Playlists, more.as_deref(), whose.as_ref()).await,
                        Page::ChannelSearch(key, q) => browse::channel(&http, key, browse::Tab::Search(q), more.as_deref(), whose.as_ref()).await,
                        Page::Topic(_, token) => b.session.topic(&http, more.as_deref().unwrap_or(token)).await,
                        Page::Charts { hyped } => browse::charts(&http, *hyped).await,
                        Page::Chart { id, .. } | Page::Public { id, .. } => browse::playlist(&http, id, more.as_deref()).await,
                        Page::Shorts => {
                            // Once refused, it isn't tried before each part: that doubles the wait.
                            let mine = if b.session.on() && !b.shorts_plain.load(Relaxed) { b.session.shorts(&http, more.as_deref()).await.map_err(|e| log::warn!("shorts, signed in: {e:#}")).ok() } else { None };
                            match mine.filter(|l| !l.shorts.is_empty()) {
                                Some(l) => Ok(l),
                                None => {
                                    b.shorts_plain.store(b.session.on(), Relaxed);
                                    browse::shorts(&http, more.as_deref()).await
                                }
                            }
                        }
                        _ => Ok(Default::default()),
                    };
                    if turn == b.session.turn() && found.as_ref().is_err_and(|e| e.is::<crate::account::Expired>()) {
                        let _ = b.tx.send(Resp::Account(SaidAccount::Expired));
                    }
                    Resp::List { page, ask, found: found.map_err(|e| said("list", &e)) }
                }
                Req::Suggest { typed } => {
                    let found = browse::suggest(&b.http(), &typed).await.map_err(|e| log::debug!("suggestions: {e:#}")).unwrap_or_default();
                    Resp::Suggest { typed, found }
                }
                Req::Ahead { id, sizes } => {
                    // Counted like any other. Unanswered, it's asked for once it's gone to.
                    if !b.may_ready(&id) {
                        return;
                    }
                    let found = b.video(&id).await.map_err(|e| log::debug!("not got ready: {e:#}")).ok().map(Box::new);
                    let list = match found.as_ref().filter(|_| sizes) {
                        Some(s) => b.sizes(&s.hls).await.map_err(|e| log::debug!("sizes: {e:#}")).ok().map(|s| s.1),
                        None => None,
                    };
                    Resp::Ahead { id, found, list }
                }
                Req::Names { ids } => {
                    use futures_util::StreamExt as _;
                    let http = &b.http();
                    let each = ids.into_iter().map(|id| async move {
                        let (title, whose) = browse::name(http, &id).await.map_err(|e| log::debug!("name: {e:#}")).ok()?;
                        Some((id, title, whose))
                    });
                    Resp::Names(futures_util::stream::iter(each).buffer_unordered(FEED_AT_ONCE).filter_map(async |n| n).collect().await)
                }
                Req::Mix { id, video } => {
                    let http = b.http();
                    let mine = if b.session.on() { b.session.mix(&http, &id, &video).await.map_err(|e| log::warn!("mix, signed in: {e:#}")).ok() } else { None };
                    let found = match mine.filter(|(_, v)| !v.is_empty()) {
                        Some(m) => Ok(m),
                        None => browse::mix(&http, &id, &video).await.map_err(|e| said("mix", &e)),
                    };
                    Resp::Mix { id, video, found }
                }
                Req::Offers { id } => {
                    let found = b.offers(&id).await.map_err(|e| said("download", &e));
                    Resp::Offers { id, found }
                }
                Req::Account(ask) => {
                    let turn = b.session.turn();
                    match b.account(ask).await {
                        Some(said @ SaidAccount::Who(_)) => Resp::Account(said),
                        // What the account before has is of no use to this one.
                        Some(said) if turn == b.session.turn() => Resp::Account(said),
                        _ => return,
                    }
                }
                Req::Art { key, url } => {
                    let art = match url {
                        Some(url) => b.art(&url).await.map_err(|e| log::debug!("art: {e:#}")).ok(),
                        None => None,
                    };
                    Resp::Art { key, art }
                }
            };
            if b.tx.send(resp).is_ok() {
                b.wake();
            }
        });
    }

    /// Opens Google's sign-in window; what comes of it is asked of YouTube.
    pub fn sign_in(&self, cancelled: impl FnOnce() + Send + 'static) {
        use crate::login::Outcome;
        let (b, dir) = (self.clone(), self.data_dir.join("sign-in"));
        crate::login::spawn(dir.clone(), move |outcome| {
            match outcome {
                Outcome::Cookie(c) => b.request(Req::Account(AskAccount::SignIn(c))),
                Outcome::Cancelled => {
                    cancelled();
                    b.wake();
                }
                Outcome::Failed(e) => {
                    let _ = b.tx.send(Resp::Account(SaidAccount::Who(Err(e))));
                    b.wake();
                }
            }
            // The window's own copy of the sign-in.
            crate::login::forget(&dir);
        });
    }

    async fn account(&self, ask: AskAccount) -> Option<SaidAccount> {
        let (http, session) = (self.http(), self.session.clone());
        let failed = |what: &str, e: anyhow::Error| if e.is::<crate::account::Expired>() { Err(SaidAccount::Expired) } else { Ok(said(what, &e)) };
        // Only once YouTube says whose it is does it come into use.
        let take = async |cookies: String| {
            let who = session.who(&http, Some(&cookies)).await?;
            let (s, w) = (session.clone(), who.clone());
            tokio::task::spawn_blocking(move || s.take(&w, cookies)).await??;
            anyhow::Ok(who)
        };
        // The Keychain may ask something first, so it's not waited for here.
        match ask {
            AskAccount::Load(id) => {
                let s = session.clone();
                if !tokio::task::spawn_blocking(move || s.load(&id)).await.unwrap_or(false) {
                    return Some(SaidAccount::Expired);
                }
                Some(match session.who(&http, None).await {
                    Ok(w) => {
                        let who = w.clone();
                        let _ = tokio::task::spawn_blocking(move || session.named(&who)).await;
                        SaidAccount::Who(Ok(w))
                    }
                    Err(e) => failed("account", e).map_or_else(|e| e, |why| SaidAccount::Who(Err(why))),
                })
            }
            AskAccount::Switch(id) => {
                let s = session.clone();
                let cookies = tokio::task::spawn_blocking(move || s.cookies_of(&id)).await.ok().flatten();
                let found = match cookies {
                    Some(c) => take(c).await,
                    None => Err(crate::account::Expired.into()),
                };
                Some(SaidAccount::Who(found.map_err(|e| said("account", &e))))
            }
            AskAccount::SignIn(cookies) => Some(SaidAccount::Who(take(cookies).await.map_err(|e| said("sign-in", &e)))),
            AskAccount::SignOut => {
                let _ = tokio::task::spawn_blocking(move || session.sign_out()).await;
                None
            }
            AskAccount::Subscriptions => Some(match session.subscriptions(&http).await {
                Ok(all) => SaidAccount::Subscriptions(Ok(all)),
                Err(e) => failed("subscriptions", e).map_or_else(|e| e, |why| SaidAccount::Subscriptions(Err(why))),
            }),
            AskAccount::Subscribe { id, on } => session.subscribe(&http, &id, on).await.err().map(|e| failed("subscribe", e).map_or_else(|e| e, SaidAccount::NotTold)),
            AskAccount::Playlists => Some(match session.playlists(&http).await {
                Ok(all) => SaidAccount::Playlists(Ok(all)),
                Err(e) => failed("playlists", e).map_or_else(|e| e, |why| SaidAccount::Playlists(Err(why))),
            }),
            AskAccount::PlaylistsFor(id) => Some(match session.playlists_for(&http, &id).await {
                Ok(all) => SaidAccount::PlaylistsFor(id, Ok(all)),
                Err(e) => failed("playlists", e).map_or_else(|e| e, |why| SaidAccount::PlaylistsFor(id, Err(why))),
            }),
            AskAccount::Edit(edit) => Some(match session.edit(&http, edit.clone()).await {
                Ok(id) => SaidAccount::Edited(edit, id),
                Err(e) => failed("playlist", e).map_or_else(|e| e, SaidAccount::NotTold),
            }),
            // Quietly: a viewing not counted is no reason to interrupt it.
            AskAccount::Watch { id, ask } => match session.watch(&http, &id).await {
                Ok(viewing) => Some(SaidAccount::Watching { ask, viewing }),
                Err(e) => {
                    log::warn!("history: {}", crate::ui::without_urls(format!("{e:#}")));
                    None
                }
            },
            AskAccount::Seen { viewing, at, last } => {
                if let Err(e) = session.seen(&http, &viewing, at, last).await {
                    log::warn!("history: {}", crate::ui::without_urls(format!("{e:#}")));
                }
                None
            }
            AskAccount::Like { id, on } => session.like(&http, &id, on).await.err().map(|e| failed("like", e).map_or_else(|e| e, SaidAccount::NotTold)),
        }
    }

    /// Whether `id` may be got ready: it is already, or YouTube may be asked for one more.
    fn may_ready(&self, id: &str) -> bool {
        let there = self.ready.lock().unwrap().iter().any(|r| r.id == id && r.since.elapsed() < READY_FOR && r.stream.initialized());
        there || self.care.lock().unwrap().may_warm(SystemTime::now())
    }

    /// `id`'s stream didn't play: the next try asks for another.
    pub fn stale(&self, id: &str) {
        self.ready.lock().unwrap().retain(|r| r.id != id);
    }

    /// `id`'s stream, from when it was got ready if it was lately.
    pub async fn video(&self, id: &str) -> anyhow::Result<yt::Stream> {
        let stream = {
            let mut ready = self.ready.lock().unwrap();
            ready.retain(|r| r.since.elapsed() < READY_FOR);
            match ready.iter().find(|r| r.id == id) {
                Some(r) => r.stream.clone(),
                None => {
                    let stream = Arc::default();
                    ready.push(Ready { id: id.to_owned(), since: Instant::now(), stream: Arc::clone(&stream), sizes: Arc::default() });
                    if ready.len() > READY {
                        ready.remove(0);
                    }
                    stream
                }
            }
        };
        stream.get_or_try_init(|| self.ask_video(id)).await.cloned()
    }

    async fn offers(&self, id: &str) -> anyhow::Result<Vec<crate::downloads::Offer>> {
        let s = self.video(id).await?;
        anyhow::ensure!(!s.video.live, "{}", crate::tr!("download-live"));
        let mut all = crate::downloads::offers(&s.files, &[]);
        if all.is_empty() {
            all = crate::downloads::offers(&s.files, &yt::qualities(&self.http(), &s.hls).await?.0);
        }
        anyhow::ensure!(!all.is_empty(), "{}", crate::tr!("video-no-stream"));
        Ok(all)
    }

    async fn visitor(&self) -> anyhow::Result<String> {
        let mut kept = self.visitor.lock().await;
        Ok(match &*kept {
            Some(v) => v.clone(),
            None => kept.insert(yt::visitor(&self.http()).await?).clone(),
        })
    }

    /// The sizes the stream at `hls` comes in, asked for once.
    async fn sizes(&self, hls: &str) -> anyhow::Result<(Vec<yt::Quality>, String)> {
        let cell = self.ready.lock().unwrap().iter().find(|r| r.stream.get().is_some_and(|s| s.hls == hls)).map(|r| Arc::clone(&r.sizes)).unwrap_or_default();
        let http = self.http();
        cell.get_or_try_init(|| yt::qualities(&http, hls)).await.cloned()
    }

    async fn ask_video(&self, id: &str) -> anyhow::Result<yt::Stream> {
        // Asked again and again, it only refuses for longer.
        if self.care.lock().unwrap().quiet(SystemTime::now(), PAUSE) {
            return Err(yt::Bot.into());
        }
        let http = self.http();
        let visitor = self.visitor().await?;
        let found = yt::resolve(&http, &visitor, id).await;
        if found.as_ref().is_err_and(|e| e.is::<yt::Bot>()) {
            self.care.lock().unwrap().refuse(SystemTime::now(), &self.data_dir);
        }
        found
    }

    async fn colours(&self, url: &str, lie: [u32; 2]) -> anyhow::Result<Vec<crate::art::Colours>> {
        let bytes = self.http().get(url).send().await?.error_for_status()?.bytes().await?;
        tokio::task::spawn_blocking(move || crate::art::colours(&bytes, lie)).await?
    }

    async fn art(&self, url: &str) -> anyhow::Result<Art> {
        let bytes = self.http().get(url).send().await?.error_for_status()?.bytes().await?;
        tokio::task::spawn_blocking(move || crate::art::process(&bytes)).await?
    }
}

/// `e` for the log, and as the interface says it.
pub fn said(what: &str, e: &anyhow::Error) -> String {
    log::warn!("{what}: {e:#}");
    if unreached(e) { crate::tr!("video-unreachable").to_owned() } else { crate::ui::without_urls(format!("{e:#}")) }
}

/// Whether `e` is YouTube not answering at all, rather than what it answered.
fn unreached(e: &anyhow::Error) -> bool {
    e.chain().filter_map(|c| c.downcast_ref::<reqwest::Error>()).any(|e| e.is_connect() || e.is_timeout())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn after_a_refusal_nothing_is_got_ready_for_a_while() {
        let now = SystemTime::now();
        let mut c = Care::default();
        assert_eq!((0..20).filter(|_| c.may_warm(now)).count(), WARM);
        assert!(c.may_warm(now + WARM_IN));
        c.refused = Some(now + WARM_IN);
        let later = now + WARM_IN + Duration::from_secs(60);
        assert!(!c.may_warm(later) && c.quiet(now + WARM_IN + Duration::from_secs(5), PAUSE) && !c.quiet(later, PAUSE));
        assert!(c.may_warm(now + WARM_IN + QUIET));
    }

    #[test]
    fn a_refusal_outlives_the_app() {
        let dir = std::env::temp_dir().join(format!("damru-care-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let now = SystemTime::now();
        assert!(!Care::load(&dir).quiet(now, QUIET));
        Care::default().refuse(now, &dir);
        let mut c = Care::load(&dir);
        assert!(!c.may_warm(now + Duration::from_secs(60)) && c.may_warm(now + QUIET + Duration::from_secs(1)));
        // The clock was set back.
        assert!(!c.quiet(now - Duration::from_secs(60), QUIET));
        std::fs::write(dir.join(REFUSED), "what").unwrap();
        assert!(!Care::load(&dir).quiet(now, QUIET));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

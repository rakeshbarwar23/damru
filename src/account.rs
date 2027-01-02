//! The Google accounts, once signed in (login.rs gives their cookies), one of them in use: YouTube's own lists for
//! it, and what's done here told to YouTube: subscriptions, likes, playlists and what's watched.
//! The cookies are kept in the Keychain (vault.rs) and go to YouTube only. The videos' streams
//! are still asked for with no account.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use sha1::Digest as _;

use crate::browse::{Channel, Listing, body, find, text};

const ORIGIN: &str = "https://www.youtube.com";
/// What the cookies are called in the Keychain.
const SECRET: &str = "google-session";
/// Parts of the subscriptions asked for, at most: a hundred or so channels each.
const PARTS: usize = 40;

/// Whose account it is, as the sidebar shows it.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Who {
    pub name: String,
    #[serde(default)]
    pub handle: String,
    #[serde(default)]
    pub photo: Option<String>,
}

impl Who {
    /// What tells it from another account.
    pub fn id(&self) -> &str {
        if self.handle.is_empty() { &self.name } else { &self.handle }
    }
}

/// One of the account's own lists on YouTube.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shelf {
    ForYou,
    Subscriptions,
    WatchLater,
    Liked,
    History,
}

impl Shelf {
    fn id(self) -> &'static str {
        match self {
            Self::ForYou => "FEwhat_to_watch",
            Self::Subscriptions => "FEsubscriptions",
            Self::WatchLater => "VLWL",
            Self::Liked => "VLLL",
            Self::History => "FEhistory",
        }
    }
}

/// A playlist of the account's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    /// "12 videos", as YouTube puts it.
    pub count: String,
    pub picture: Option<String>,
    /// It has the video that was asked about.
    pub has: bool,
}

/// A change to the account's playlists.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    /// A new one, with these in it.
    New { name: String, videos: Vec<String> },
    Rename { id: String, name: String },
    Delete { id: String },
    Put { id: String, video: String, on: bool },
}

/// One viewing, as YouTube counts it: where to say how much was seen.
#[derive(Clone, Debug, PartialEq)]
pub struct Viewing {
    /// The account it's told for, whichever is in use by then.
    whose: String,
    url: Option<String>,
    cpn: String,
}

#[cfg(test)]
impl Viewing {
    pub fn made_up() -> Self {
        Self { whose: String::new(), url: None, cpn: nonce() }
    }
}

/// YouTube no longer takes the sign-in.
#[derive(Debug)]
pub struct Expired;

impl std::fmt::Display for Expired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(crate::tr!("account-expired"))
    }
}

impl std::error::Error for Expired {}

/// An account's cookies.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
struct Kept {
    /// [`Who::id`]; empty until it's known, for one signed in before there could be several.
    id: String,
    cookies: String,
}

#[derive(Default)]
struct Held {
    all: Vec<Kept>,
    /// The one in use.
    now: Option<String>,
    /// They've been read from the Keychain.
    read: bool,
}

impl Held {
    fn current(&self) -> Option<&Kept> {
        self.all.iter().find(|k| Some(&k.id) == self.now.as_ref())
    }

    /// `kept` in place of any that's the same account.
    fn put(&mut self, kept: Kept) {
        self.all.retain(|k| k.id != kept.id && cookie(&k.cookies, "SAPISID") != cookie(&kept.cookies, "SAPISID"));
        self.now = Some(kept.id.clone());
        self.all.push(kept);
    }
}

/// The accounts as the Keychain has them, all in one entry: it asks once for each. Before there
/// could be several, it was the cookies alone.
fn read_kept(text: &str) -> Vec<Kept> {
    let all = serde_json::from_str(text).unwrap_or_else(|_| vec![Kept { id: String::new(), cookies: text.to_owned() }]);
    all.into_iter().filter(|k| cookie(&k.cookies, "SAPISID").is_some()).collect()
}

/// Who's signed in, and as which account.
#[derive(Clone)]
pub struct Session {
    held: Arc<Mutex<Held>>,
    /// Goes up as another account comes into use: what was asked before is of no use then.
    turn: Arc<AtomicU64>,
    dir: PathBuf,
    /// The site's player's number, which it wants back with a request for a video.
    player: Arc<tokio::sync::OnceCell<u32>>,
}

impl Session {
    pub fn new(dir: &Path) -> Self {
        Self { held: Default::default(), turn: Default::default(), dir: dir.to_owned(), player: Default::default() }
    }

    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        self.held.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Them, read from the Keychain the first time, which can wait for its question to be
    /// answered: not for the interface's thread.
    fn read(&self) -> std::sync::MutexGuard<'_, Held> {
        let mut h = self.held();
        if !std::mem::replace(&mut h.read, true) {
            // Dev hook: FLICK_COOKIE, in debug builds, is signed in with it.
            let dev = std::env::var("FLICK_COOKIE").ok().filter(|_| cfg!(debug_assertions));
            let text = dev.or_else(|| crate::vault::get(SECRET, &self.dir).and_then(|b| String::from_utf8(b).ok()));
            h.all = text.map(|t| read_kept(&t)).unwrap_or_default();
        }
        h
    }

    fn save(&self, h: &Held) -> anyhow::Result<()> {
        if h.all.is_empty() {
            crate::vault::delete(SECRET, &self.dir);
            return Ok(());
        }
        crate::vault::set(SECRET, &self.dir, &serde_json::to_vec(&h.all)?)
    }

    /// The account `id` is in use, as it was the last time. Whether it's there.
    pub fn load(&self, id: &str) -> bool {
        let mut h = self.read();
        // One from before they had names, and the dev hook's.
        let found = h.all.iter().find(|k| k.id == id).or_else(|| h.all.iter().find(|k| k.id.is_empty() || id.is_empty()));
        h.now = found.map(|k| k.id.clone());
        h.now.is_some()
    }

    pub fn on(&self) -> bool {
        self.held().current().is_some()
    }

    /// Which account is in use, as a number that changes with it.
    pub fn turn(&self) -> u64 {
        self.turn.load(Ordering::SeqCst)
    }

    /// The cookies of the account `id`, for [`Self::who`].
    pub fn cookies_of(&self, id: &str) -> Option<String> {
        self.read().all.iter().find(|k| k.id == id).map(|k| k.cookies.clone())
    }

    /// The account `who`, whose `cookies` these are, is in use from now on: a new one, one
    /// signed in again, or another of those there.
    pub fn take(&self, who: &Who, cookies: String) -> anyhow::Result<()> {
        let mut h = self.read();
        let before = h.all.clone();
        // Renewed meanwhile, those are the ones to have.
        let kept = h.all.iter().find(|k| cookie(&k.cookies, "SAPISID") == cookie(&cookies, "SAPISID")).map_or(cookies, |k| k.cookies.clone());
        h.put(Kept { id: who.id().to_owned(), cookies: kept });
        self.turn.fetch_add(1, Ordering::SeqCst);
        // Only changed places, there's nothing to save, and the Keychain isn't bothered.
        let same = before.len() == h.all.len() && before.iter().all(|k| h.all.contains(k));
        if same { Ok(()) } else { self.save(&h) }
    }

    /// The one in use is `who`: its name is kept, if it had none or another.
    pub fn named(&self, who: &Who) {
        let mut h = self.held();
        let Some(k) = h.current().filter(|k| k.id != who.id()).cloned() else { return };
        h.put(Kept { id: who.id().to_owned(), ..k });
        if let Err(e) = self.save(&h) {
            log::warn!("the account's name not saved: {e:#}");
        }
    }

    /// Lets go of the one in use. The others stay, none of them in use.
    pub fn sign_out(&self) {
        let mut h = self.read();
        let Some(id) = h.now.take() else { return };
        h.all.retain(|k| k.id != id);
        self.turn.fetch_add(1, Ordering::SeqCst);
        if let Err(e) = self.save(&h) {
            log::warn!("signing out not saved: {e:#}");
        }
    }

    /// Takes the cookies YouTube renewed, unless that account has been signed out meanwhile.
    fn renew(&self, sent: &str, new: &[String]) {
        let mut h = self.held();
        let Some(k) = h.all.iter_mut().find(|k| cookie(&k.cookies, "SAPISID") == cookie(sent, "SAPISID")) else { return };
        let (merged, lasting) = renewed(&k.cookies, new);
        if merged == k.cookies {
            return;
        }
        k.cookies = merged;
        // The rest change with every answer, and an old one is as good.
        if lasting && let Err(e) = self.save(&h) {
            log::warn!("renewed sign-in not saved: {e:#}");
        }
    }

    fn current(&self) -> anyhow::Result<Kept> {
        Ok(self.held().current().cloned().ok_or(Expired)?)
    }

    /// Asks YouTube as the one signed in.
    async fn post(&self, http: &reqwest::Client, endpoint: &str, ask: Value) -> anyhow::Result<Value> {
        self.post_as(self.current()?.cookies, http, endpoint, ask).await
    }

    async fn post_as(&self, cookies: String, http: &reqwest::Client, endpoint: &str, ask: Value) -> anyhow::Result<Value> {
        let proof = proof(&cookies, crate::library::now()).ok_or(Expired)?;
        let resp = http
            .post(format!("{}/youtubei/v1/{endpoint}?prettyPrint=false", crate::yt::host(ORIGIN)))
            .header("User-Agent", crate::yt::UA)
            .header("Origin", ORIGIN)
            .header("X-Origin", ORIGIN)
            .header("X-Goog-AuthUser", "0")
            .header("Authorization", proof)
            .header("Cookie", &cookies)
            .timeout(std::time::Duration::from_secs(20))
            .json(&body(ask))
            .send()
            .await?;
        if resp.status() == reqwest::StatusCode::UNAUTHORIZED {
            return Err(Expired.into());
        }
        let resp = resp.error_for_status()?;
        let new: Vec<String> = resp.headers().get_all("set-cookie").iter().filter_map(|v| v.to_str().ok().map(str::to_owned)).collect();
        let answer: Value = resp.json().await?;
        if signed_out(&answer) {
            return Err(Expired.into());
        }
        if !new.is_empty() {
            let me = self.clone();
            tokio::task::spawn_blocking(move || me.renew(&cookies, &new));
        }
        Ok(answer)
    }

    /// The site's word on a change: an error if it wasn't made.
    async fn write(&self, http: &reqwest::Client, endpoint: &str, ask: Value) -> anyhow::Result<Value> {
        let answer = self.post(http, endpoint, ask).await?;
        anyhow::ensure!(answer["status"].as_str().is_none_or(|s| s.contains("SUCCEEDED")), "{}", crate::tr!("account-refused"));
        Ok(answer)
    }

    /// What the site says about a video, to the one signed in.
    pub async fn details(&self, http: &reqwest::Client, id: &str) -> anyhow::Result<crate::browse::Details> {
        Ok(crate::browse::read_details(&self.post(http, "next", json!({"videoId": id})).await?, id))
    }

    pub async fn playlists(&self, http: &reqwest::Client) -> anyhow::Result<Vec<Playlist>> {
        let mut all: Vec<Playlist> = Vec::new();
        let mut ask = json!({"browseId": "FEplaylist_aggregation"});
        for _ in 0..PARTS {
            let answer = self.post(http, "browse", ask).await?;
            let had = all.len();
            for p in read_playlists(&answer) {
                if !all.iter().any(|o| o.id == p.id) {
                    all.push(p);
                }
            }
            match crate::browse::listing(&answer, None).more.filter(|_| all.len() > had) {
                Some(token) => ask = json!({"continuation": token}),
                None => break,
            }
        }
        // These have rows of their own.
        all.retain(|p| p.id != "WL" && p.id != "LL");
        Ok(all)
    }

    /// The videos of the playlist `id`, or the next of them.
    pub async fn playlist(&self, http: &reqwest::Client, id: &str, more: Option<&str>) -> anyhow::Result<Listing> {
        let ask = more.map_or_else(|| json!({"browseId": format!("VL{id}")}), |c| json!({"continuation": c}));
        Ok(crate::browse::listing(&self.post(http, "browse", ask).await?, None))
    }

    /// The playlists `video` can go in, Watch later first, and whether it's in them.
    pub async fn playlists_for(&self, http: &reqwest::Client, video: &str) -> anyhow::Result<Vec<Playlist>> {
        let answer = self.post(http, "playlist/get_add_to_playlist", json!({"videoIds": [video], "excludeWatchLater": false})).await?;
        Ok(find(&answer, "playlistAddToOptionRenderer").into_iter().filter_map(read_option).collect())
    }

    /// Makes a change to the playlists: the new one's id.
    pub async fn edit(&self, http: &reqwest::Client, edit: Edit) -> anyhow::Result<Option<String>> {
        // YouTube errors out on names with these.
        let clean = |n: &str| n.trim().replace(['<', '>'], "");
        let change = |id: &str, action: Value| json!({"playlistId": id, "actions": [action]});
        match edit {
            Edit::New { name, videos } => {
                let made = self.write(http, "playlist/create", json!({"title": clean(&name), "privacyStatus": "PRIVATE", "videoIds": videos})).await?;
                let id = made["playlistId"].as_str().ok_or_else(|| anyhow::anyhow!("{}", crate::tr!("account-refused")))?;
                return Ok(Some(id.to_owned()));
            }
            Edit::Rename { id, name } => self.write(http, "browse/edit_playlist", change(&id, json!({"action": "ACTION_SET_PLAYLIST_NAME", "playlistName": clean(&name)}))).await?,
            Edit::Delete { id } => self.write(http, "playlist/delete", json!({"playlistId": id})).await?,
            Edit::Put { id, video, on: true } => self.write(http, "browse/edit_playlist", change(&id, json!({"action": "ACTION_ADD_VIDEO", "addedVideoId": video, "dedupeOption": "DEDUPE_OPTION_DROP_DUPLICATE"}))).await?,
            Edit::Put { id, video, on: false } => self.write(http, "browse/edit_playlist", change(&id, json!({"action": "ACTION_REMOVE_VIDEO_BY_VIDEO_ID", "removedVideoId": video}))).await?,
        };
        Ok(None)
    }

    /// The number of the player the site uses now, out of the page it's embedded with, or else
    /// out of the player itself.
    async fn player(&self, http: &reqwest::Client) -> anyhow::Result<u32> {
        let get = async |path: String| anyhow::Ok(http.get(format!("{}{path}", crate::yt::host(ORIGIN))).header("User-Agent", crate::yt::UA).send().await?.error_for_status()?.text().await?);
        let number = self.player.get_or_try_init(|| async {
            if let Some(n) = get("/embed/".into()).await.ok().and_then(|page| player_number(&page)) {
                return anyhow::Ok(n);
            }
            let api = get("/iframe_api".into()).await?;
            let version = player_version(&api).ok_or_else(|| anyhow::anyhow!("no player version"))?;
            let code = get(format!("/s/player/{version}/player_ias.vflset/en_US/base.js")).await?;
            player_number(&code).ok_or_else(|| anyhow::anyhow!("no player number"))
        });
        number.await.copied()
    }

    /// Tells YouTube `video` is being watched, as its own page does: it goes in the account's
    /// history. What comes back is for [`Self::seen`].
    pub async fn watch(&self, http: &reqwest::Client, video: &str) -> anyhow::Result<Viewing> {
        let me = self.current()?;
        let mut ask = json!({"videoId": video, "contentCheckOk": true, "racyCheckOk": true});
        match self.player(http).await {
            Ok(n) => ask["playbackContext"] = json!({"contentPlaybackContext": {"signatureTimestamp": n}}),
            Err(e) => log::warn!("the site's player: {e:#}"),
        }
        let answer = self.post_as(me.cookies, http, "player", ask).await?;
        let says = &answer["playbackTracking"];
        let start = says["videostatsPlaybackUrl"]["baseUrl"].as_str().ok_or_else(|| anyhow::anyhow!("nowhere to say it's watched ({})", answer["playabilityStatus"]["status"].as_str().unwrap_or("?")))?;
        let cpn = nonce();
        self.ping(&me.id, http, start, &[("ver", "2"), ("c", "WEB"), ("cpn", &cpn)]).await?;
        Ok(Viewing { whose: me.id, url: says["videostatsWatchtimeUrl"]["baseUrl"].as_str().map(str::to_owned), cpn })
    }

    /// `from` to `to` of it was seen, seconds, `after` as many since it began; `last`: and it was
    /// left there. YouTube picks up there the next time, anywhere.
    pub async fn seen(&self, http: &reqwest::Client, v: &Viewing, [from, to, after]: [f32; 3], last: bool) -> anyhow::Result<()> {
        let Some(url) = &v.url else { return Ok(()) };
        let [from, to, after] = [from, to, after].map(|s| format!("{s:.3}"));
        let mut q = vec![("ver", "2"), ("c", "WEB"), ("cpn", v.cpn.as_str()), ("cmt", &to), ("st", &from), ("et", &to), ("rt", &after), ("state", if last { "paused" } else { "playing" })];
        if last {
            q.push(("final", "1"));
        }
        self.ping(&v.whose, http, url, &q).await
    }

    async fn ping(&self, whose: &str, http: &reqwest::Client, url: &str, query: &[(&str, &str)]) -> anyhow::Result<()> {
        let url = url::Url::parse(url)?;
        anyhow::ensure!(ours(&url), "statistics for elsewhere");
        let cookies = self.held().all.iter().find(|k| k.id == whose).map(|k| k.cookies.clone()).ok_or(Expired)?;
        http.get(url).query(query).header("User-Agent", crate::yt::UA).header("Origin", ORIGIN).header("Referer", format!("{ORIGIN}/")).header("Cookie", cookies).timeout(std::time::Duration::from_secs(20)).send().await?.error_for_status()?;
        Ok(())
    }

    /// Whose `cookies` these are, or the ones in use.
    pub async fn who(&self, http: &reqwest::Client, cookies: Option<&str>) -> anyhow::Result<Who> {
        let cookies = cookies.map_or_else(|| self.current().map(|k| k.cookies), |c| Ok(c.to_owned()))?;
        let answer = self.post_as(cookies, http, "account/account_menu", json!({})).await?;
        read_who(&answer).ok_or_else(|| Expired.into())
    }

    /// Some of a list: its start, or the part `more` asks for.
    pub async fn shelf(&self, http: &reqwest::Client, shelf: Shelf, more: Option<&str>) -> anyhow::Result<Listing> {
        let ask = more.map_or_else(|| json!({"browseId": shelf.id()}), |c| json!({"continuation": c}));
        Ok(crate::browse::listing(&self.post(http, "browse", ask).await?, None))
    }

    /// Home narrowed to a topic, by what asks for it or for the next of it.
    pub async fn topic(&self, http: &reqwest::Client, token: &str) -> anyhow::Result<Listing> {
        Ok(crate::browse::listing(&self.post(http, "browse", json!({"continuation": token})).await?, None))
    }

    /// Some of a mix, made for the account.
    pub async fn mix(&self, http: &reqwest::Client, id: &str, video: &str) -> anyhow::Result<(String, Vec<crate::model::Video>)> {
        crate::browse::read_mix(&self.post(http, "next", json!({"videoId": video, "playlistId": id})).await?)
    }

    /// Shorts one after another, as YouTube picks them for the account.
    pub async fn shorts(&self, http: &reqwest::Client, more: Option<&str>) -> anyhow::Result<Listing> {
        let (first, token) = match more {
            Some(m) => (None, m.to_owned()),
            None => crate::browse::read_first_short(&self.post(http, "reel/reel_item_watch", crate::browse::first_short()).await?)?,
        };
        Ok(crate::browse::read_shorts(first, &self.post(http, "reel/reel_watch_sequence", json!({"sequenceParams": token})).await?))
    }

    /// Every channel subscribed to.
    pub async fn subscriptions(&self, http: &reqwest::Client) -> anyhow::Result<Vec<Channel>> {
        let mut all: Vec<Channel> = Vec::new();
        let mut ask = json!({"browseId": "FEchannels"});
        for _ in 0..PARTS {
            let part = crate::browse::listing(&self.post(http, "browse", ask).await?, None);
            let had = all.len();
            for c in part.channels {
                if !all.iter().any(|o| o.id == c.id) {
                    all.push(c);
                }
            }
            match part.more.filter(|_| all.len() > had) {
                Some(token) => ask = json!({"continuation": token}),
                None => break,
            }
        }
        Ok(all)
    }

    pub async fn subscribe(&self, http: &reqwest::Client, channel: &str, on: bool) -> anyhow::Result<()> {
        let what = if on { "subscription/subscribe" } else { "subscription/unsubscribe" };
        self.post(http, what, json!({"channelIds": [channel]})).await.map(drop)
    }

    pub async fn like(&self, http: &reqwest::Client, video: &str, on: bool) -> anyhow::Result<()> {
        let what = if on { "like/like" } else { "like/removelike" };
        self.post(http, what, json!({"target": {"videoId": video}})).await.map(drop)
    }
}

/// Whether `u` is YouTube's own, where the cookies may go.
fn ours(u: &url::Url) -> bool {
    let host = u.host_str().unwrap_or_default();
    u.scheme() == "https" && (host == "youtube.com" || host.ends_with(".youtube.com")) || cfg!(debug_assertions) && !crate::yt::host("").is_empty() && u.as_str().starts_with(crate::yt::host(""))
}

/// `"STS":20345` in a page, `signatureTimestamp:20345` in the player's code.
fn player_number(text: &str) -> Option<u32> {
    ["\"STS\":", "signatureTimestamp:", "signatureTimestamp\":", "sts:"].iter().find_map(|key| {
        text.match_indices(key).find_map(|(i, _)| {
            let digits: String = text[i + key.len()..].chars().take_while(char::is_ascii_digit).collect();
            digits.parse().ok().filter(|n| (10_000..100_000).contains(n))
        })
    })
}

/// `player\/0004de42\/` in the page that hands out the player.
fn player_version(text: &str) -> Option<String> {
    text.replace('\\', "").split("/player/").skip(1).find_map(|rest| {
        let v = rest.split('/').next()?;
        (v.len() == 8 && v.bytes().all(|b| b.is_ascii_hexdigit())).then(|| v.to_owned())
    })
}

/// A viewing's own mark, as the site's player makes them: 16 letters and digits.
fn nonce() -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos());
    sha1::Sha1::digest(format!("{now} {}", std::process::id())).iter().take(16).map(|b| LETTERS[usize::from(b & 63)] as char).collect()
}

pub fn read_playlists(answer: &Value) -> Vec<Playlist> {
    let newer = find(answer, "lockupViewModel").into_iter().filter(|v| ["LOCKUP_CONTENT_TYPE_PLAYLIST", "LOCKUP_CONTENT_TYPE_COURSE", "LOCKUP_CONTENT_TYPE_PODCAST"].iter().any(|t| v["contentType"] == *t)).filter_map(|v| {
        let count = find(&v["contentImage"], "thumbnailBadgeViewModel").iter().find_map(|b| b["text"].as_str()).unwrap_or_default().to_owned();
        let picture = find(&v["contentImage"], "image").iter().find_map(|i| crate::browse::image(i));
        Some(Playlist { id: v["contentId"].as_str()?.to_owned(), name: text(&v["metadata"]["lockupMetadataViewModel"]["title"]), count, picture, has: false })
    });
    let older = ["gridPlaylistRenderer", "playlistRenderer"].into_iter().flat_map(|k| find(answer, k)).filter_map(|v| {
        let count = Some(text(&v["videoCountText"])).filter(|c| !c.is_empty()).unwrap_or_else(|| text(&v["videoCountShortText"]));
        let picture = crate::browse::image(&v["thumbnail"]).or_else(|| crate::browse::image(&v["thumbnails"][0]));
        Some(Playlist { id: v["playlistId"].as_str()?.to_owned(), name: text(&v["title"]), count, picture, has: false })
    });
    newer.chain(older).filter(|p| !p.name.is_empty()).collect()
}

fn read_option(v: &Value) -> Option<Playlist> {
    Some(Playlist { id: v["playlistId"].as_str()?.to_owned(), name: text(&v["title"]), has: v["containsSelectedVideos"] == "ALL", ..Default::default() })
}

/// The value of `name` in a `Cookie` header.
fn cookie<'a>(all: &'a str, name: &str) -> Option<&'a str> {
    all.split(';').find_map(|c| c.trim().split_once('=').filter(|(n, v)| *n == name && !v.is_empty())).map(|(_, v)| v)
}

/// What YouTube's own page sends to show it holds the cookies: a hash of one, with the time.
fn proof(cookies: &str, now: i64) -> Option<String> {
    let first = cookie(cookies, "SAPISID").or_else(|| cookie(cookies, "__Secure-3PAPISID"))?;
    let said = [("SAPISIDHASH", Some(first)), ("SAPISID1PHASH", cookie(cookies, "__Secure-1PAPISID")), ("SAPISID3PHASH", cookie(cookies, "__Secure-3PAPISID"))];
    let each = said.into_iter().filter_map(|(kind, secret)| {
        let hash: String = sha1::Sha1::digest(format!("{now} {} {ORIGIN}", secret?)).iter().map(|b| format!("{b:02x}")).collect();
        Some(format!("{kind} {now}_{hash}"))
    });
    Some(each.collect::<Vec<_>>().join(" "))
}

/// `now` with the values `new` (`Set-Cookie` headers) gives those it has, and whether one that
/// matters for staying signed in is among them.
fn renewed(now: &str, new: &[String]) -> (String, bool) {
    let mut all: Vec<(String, String)> = now.split(';').filter_map(|c| c.trim().split_once('=')).map(|(n, v)| (n.to_owned(), v.to_owned())).collect();
    let mut lasting = false;
    for set in new {
        let Some((name, value)) = set.split(';').next().and_then(|c| c.trim().split_once('=')) else { continue };
        if value.is_empty() || value == "EXPIRED" || set.to_ascii_lowercase().contains("max-age=0") {
            continue;
        }
        if let Some((_, had)) = all.iter_mut().find(|(n, v)| n == name && v != value) {
            value.clone_into(had);
            lasting |= !name.ends_with("SIDCC");
        }
    }
    (all.iter().map(|(n, v)| format!("{n}={v}")).collect::<Vec<_>>().join("; "), lasting)
}

/// YouTube answered as it does someone with no account.
fn signed_out(answer: &Value) -> bool {
    let said = &answer["responseContext"]["serviceTrackingParams"];
    find(said, "params").iter().filter_map(|p| p.as_array()).flatten().any(|p| p["key"] == "logged_in" && p["value"] == "0")
}

fn read_who(answer: &Value) -> Option<Who> {
    let head = *find(answer, "activeAccountHeaderRenderer").first()?;
    let name = text(&head["accountName"]);
    (!name.is_empty()).then(|| Who { name, handle: Some(text(&head["channelHandle"])).filter(|h| !h.is_empty()).unwrap_or_else(|| text(&head["email"])), photo: crate::browse::image(&head["accountPhoto"]) })
}

#[cfg(test)]
mod tests {
    use super::*;

    const COOKIES: &str = "SID=a; SAPISID=secret/x; __Secure-3PAPISID=secret/x; SIDCC=one; EMPTY=";

    #[test]
    fn the_proof_is_the_one_youtubes_page_sends() {
        let p = proof(COOKIES, 1_700_000_000).unwrap();
        // echo -n "1700000000 secret/x https://www.youtube.com" | sha1sum
        assert_eq!(p, format!("SAPISIDHASH 1700000000_{HASH} SAPISID3PHASH 1700000000_{HASH}"));
        assert!(proof("SID=a; EMPTY=", 1).is_none());
        assert_eq!(cookie(COOKIES, "EMPTY"), None);
    }
    const HASH: &str = "6ff7922a50dc03f24279a9daae7333ac57513328";

    #[test]
    fn renewed_cookies_replace_only_those_there() {
        let set = |s: &str| s.to_owned();
        let (c, lasting) = renewed("SID=a; SIDCC=one", &[set("SIDCC=two; Path=/; Secure"), set("NEW=x"), set("SID=; Max-Age=0")]);
        assert_eq!((c.as_str(), lasting), ("SID=a; SIDCC=two", false));
        let (c, lasting) = renewed("SID=a; __Secure-1PSIDTS=old", &[set("__Secure-1PSIDTS=new; HttpOnly"), set("SID=gone; Max-Age=0")]);
        assert_eq!((c.as_str(), lasting), ("SID=a; __Secure-1PSIDTS=new", true));
    }

    #[test]
    fn signing_out_is_not_undone_by_a_late_answer() {
        let dir = std::env::temp_dir().join(format!("flick-session-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let s = Session::new(&dir);
        assert!(!s.load("@a"));
        s.take(&named("@a"), COOKIES.into()).unwrap();
        assert!(Session::new(&dir).load("@a"), "kept for the next start");
        s.renew(COOKIES, &["SID=b".into()]);
        assert!(s.current().unwrap().cookies.starts_with("SID=b"));
        s.sign_out();
        s.renew(COOKIES, &["SID=c".into()]);
        assert!(!s.on() && !Session::new(&dir).load("@a"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn named(handle: &str) -> Who {
        Who { name: "Rakesh".into(), handle: handle.into(), photo: None }
    }

    #[test]
    fn several_accounts_are_kept_and_one_is_in_use() {
        let dir = std::env::temp_dir().join(format!("flick-accounts-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ids = |s: &Session| s.held().all.iter().map(|k| k.id.clone()).collect::<Vec<_>>();
        // One from before there could be several: the cookies alone.
        crate::vault::set(SECRET, &dir, COOKIES.as_bytes()).unwrap();
        let s = Session::new(&dir);
        assert!(s.load("@a"));
        s.named(&named("@a"));
        let turn = s.turn();
        s.take(&named("@b"), "SAPISID=other; SID=b".into()).unwrap();
        assert!(s.turn() > turn);
        assert_eq!((ids(&s), s.current().unwrap().id.as_str()), (vec!["@a".into(), "@b".into()], "@b"));
        // Cookies for one not in use are renewed too.
        s.renew(COOKIES, &["SID=new".into()]);
        assert_eq!(s.current().unwrap().cookies, "SAPISID=other; SID=b");
        // Back to the first, asked who it was with cookies older than those renewed.
        s.take(&named("@a"), COOKIES.into()).unwrap();
        assert!(s.current().unwrap().cookies.starts_with("SID=new"));
        // Signed in again, it's still one account.
        s.take(&named("@b"), "SAPISID=again".into()).unwrap();
        assert_eq!(ids(&s), ["@a", "@b"]);
        s.sign_out();
        assert!(!s.on() && s.cookies_of("@a").is_some() && s.cookies_of("@b").is_none());
        // A new start, with none in use: another signed in doesn't push out the one there.
        let s = Session::new(&dir);
        s.take(&named("@c"), "SAPISID=third".into()).unwrap();
        assert_eq!(ids(&s), ["@a", "@c"]);
        assert!(Session::new(&dir).load("@c") && !Session::new(&dir).load("@gone"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn playlists_read_in_both_shapes_and_say_whats_in_them() {
        let answer = json!([
            {"lockupViewModel": {"contentType": "LOCKUP_CONTENT_TYPE_PLAYLIST", "contentId": "PLa", "metadata": {"lockupMetadataViewModel": {"title": {"content": "Papers"}}},
                "contentImage": {"primaryThumbnail": {"thumbnailViewModel": {"image": {"sources": [{"url": "https://i.ytimg.com/a.jpg", "width": 480}]}, "overlays": [{"thumbnailBadgeViewModel": {"text": "12 videos"}}]}}}}},
            {"lockupViewModel": {"contentType": "LOCKUP_CONTENT_TYPE_VIDEO", "contentId": "no"}},
            {"gridPlaylistRenderer": {"playlistId": "PLb", "title": {"simpleText": "Music"}, "videoCountShortText": {"simpleText": "3"}}},
        ]);
        let all = read_playlists(&answer);
        assert_eq!(all.iter().map(|p| (p.id.as_str(), p.name.as_str(), p.count.as_str())).collect::<Vec<_>>(), [("PLa", "Papers", "12 videos"), ("PLb", "Music", "3")]);
        assert_eq!(all[0].picture.as_deref(), Some("https://i.ytimg.com/a.jpg"));
        let one = |has: &str| read_option(&json!({"playlistId": "WL", "title": {"simpleText": "Watch later"}, "containsSelectedVideos": has})).unwrap().has;
        assert!(one("ALL") && !one("NONE"));
    }

    #[test]
    fn the_sites_player_is_told_by_its_number() {
        assert_eq!(player_number(r#"ytcfg.set({"STS":20345,"X":1})"#), Some(20345));
        assert_eq!(player_number("a={signatureTimestamp:20999,b:1}"), Some(20999));
        assert_eq!(player_number("sts:12, no"), None);
        assert_eq!(player_version(r"var s='https:\/\/www.youtube.com\/s\/player\/0004de42\/www-widgetapi.js'").as_deref(), Some("0004de42"));
        assert_eq!(player_version("/player/en_US/x"), None);
        let n = nonce();
        assert!(n.len() == 16 && n.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)));
    }

    #[test]
    fn the_cookies_go_to_youtube_only() {
        let u = |s: &str| ours(&url::Url::parse(s).unwrap());
        assert!(u("https://s.youtube.com/api/stats/playback?x=1") && u("https://www.youtube.com/api/stats/watchtime"));
        assert!(!u("http://s.youtube.com/x") && !u("https://youtube.com.evil.example/x") && !u("https://notyoutube.com/x"));
    }

    #[test]
    fn whose_account_and_whether_it_still_counts() {
        let menu = json!({"actions": [{"openPopupAction": {"popup": {"multiPageMenuRenderer": {"header": {"activeAccountHeaderRenderer": {
            "accountName": {"simpleText": "Rakesh"}, "channelHandle": {"simpleText": "@rakesh"}, "accountPhoto": {"thumbnails": [{"url": "https://yt3.ggpht.com/me", "width": 88}]}}}}}}}]});
        assert_eq!(read_who(&menu), Some(Who { name: "Rakesh".into(), handle: "@rakesh".into(), photo: Some("https://yt3.ggpht.com/me".into()) }));
        assert_eq!(read_who(&json!({})), None);
        let said = |v: &str| json!({"responseContext": {"serviceTrackingParams": [{"service": "GFEEDBACK", "params": [{"key": "logged_in", "value": v}]}]}});
        assert!(signed_out(&said("0")) && !signed_out(&said("1")) && !signed_out(&json!({})));
    }
}

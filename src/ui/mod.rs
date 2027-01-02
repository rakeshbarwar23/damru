//! The application UI: state and the per-frame layout.
//!
//! Layout: animated background from the video's thumbnail (shader.rs) → sidebar, top bar and
//! page content → player bar → the video (slides up over the pages) → toasts.

mod account;
mod actions;
mod arrive;
mod bar;
mod channel;
mod colorpick;
mod comments;
mod controls;
mod cover_fade;
mod dev;
mod dialogs;
mod downloads;
mod drawer;
mod gestures;
mod glow;
mod hotkeys;
mod integrations;
mod mini;
mod mix;
mod next;
mod pace;
mod pages;
mod palette;
mod playback;
mod pointer_hide;
mod seek_wheel;
mod settings_file;
mod shell;
mod shorts;
mod suggest;
mod titlebar;
mod vector;
mod videos;
mod viewing;
mod volume_wheel;
mod watch;
mod wheel;
mod widgets;
mod yours;

pub use titlebar::inset as titlebar_inset;
#[cfg(target_os = "macos")]
pub use titlebar::set_view as set_titlebar_view;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use crossbeam_channel::Receiver;
use egui::{Color32, Ui};
use souvlaki::MediaControlEvent;

use crate::backend::{Backend, Resp};
use crate::link::Link;
use crate::media::Media;
use crate::model::Video;
use crate::player::Player;
use crate::shader::Background;
use crate::theme;
use dev::{dev_screenshot, dev_var};
use dialogs::{Dialog, text_field};

/// What the window shows under the video.
#[derive(Clone, PartialEq, Hash, Debug)]
pub enum Page {
    Home,
    /// The channels followed, what was watched, what was liked, and the playlists.
    Following,
    History,
    Liked,
    Playlists,
    /// One of them, by its number.
    Playlist(u64),
    /// What a search found.
    Search(String, crate::browse::Sift),
    /// A channel, by its id or "@handle".
    Channel(String),
    /// Its Shorts.
    ChannelShorts(String),
    /// What it has streamed, its playlists, and what's in it for some words.
    ChannelLive(String),
    ChannelPlaylists(String),
    ChannelSearch(String, String),
    /// Anyone's playlist, by its id.
    Public { id: String, name: String },
    /// Shorts one after another, as YouTube picks them.
    Shorts,
    /// Home narrowed to a topic, by its name and what asks for it.
    Topic(String, String),
    /// YouTube's charts: the music's, or the videos most hyped.
    Charts { hyped: bool },
    Chart { id: String, name: String },
    /// One of the account's lists on YouTube, which Home shows.
    Shelf(crate::account::Shelf),
    /// One of its playlists there, by its id.
    Online(String),
    /// Videos saved as files.
    Downloads,
    /// A sheet over the page, which stays where it is.
    Settings,
}

/// Somewhere to go back to: a page, or the video open over it.
#[derive(Clone)]
struct Spot {
    page: Page,
    video: Option<Video>,
}

impl Spot {
    fn same(&self, other: &Self) -> bool {
        self.page == other.page && self.video.as_ref().map(|v| &v.id) == other.video.as_ref().map(|v| &v.id)
    }
}

/// How many are kept.
const SPOTS: usize = 60;

/// Where the accent colour comes from (Settings › Appearance › Accent colour).
#[derive(Clone, Copy, PartialEq)]
pub enum AccentSource {
    /// The theme's own: a fixed colour, or the thumbnail's.
    Theme,
    /// `theme.conf` (every colour) or `accent.txt` (just this one) in the data folder, for
    /// wallust, pywal and the like to write.
    File,
    Custom(Color32),
}

impl AccentSource {
    /// Saved as "" (theme), "file" or "#rrggbb".
    fn from_key(v: &str) -> Self {
        match v {
            "file" => Self::File,
            v => crate::preset::hex(v).map_or(Self::Theme, Self::Custom),
        }
    }

    fn key(self) -> String {
        match self {
            Self::Theme => String::new(),
            Self::File => "file".into(),
            Self::Custom(c) => egui::ecolor::HexColor::Hex6(c).to_string(),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Theme => crate::tr!("ui-theme"),
            Self::File => crate::tr!("ui-from-file"),
            Self::Custom(_) => crate::tr!("settings-custom"),
        }
    }
}

/// User intents collected while drawing; applied after the frame's UI pass.
pub enum Action {
    Go(Page),
    /// A pasted or typed link: a video plays, a theme is offered.
    OpenLink(Link),
    Seek(f32),
    /// The video's own view, over the pages.
    Watch(bool),
    /// Into the mini player (true) or back to the full window.
    Mini(bool),
}

/// Giving memory back while the window stays hidden (`trim_hidden`).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Trim {
    /// Not yet.
    No,
    /// Pictures forgotten; one frame is painted so their textures go now.
    Paint,
    /// Done, until the window is shown again.
    Done,
}

pub struct Channels {
    pub resp_rx: Receiver<Resp>,
    pub media_rx: Receiver<MediaControlEvent>,
}

/// A connection test: running (`Some(None)`), or whether it worked and what to say.
type ProxyTest = Option<Option<(bool, String)>>;

pub struct App {
    backend: Backend,
    ch: Channels,
    media: Option<Media>,
    /// Keeps the computer awake while playing.
    awake: Option<crate::awake::Awake>,
    bg: Option<Background>,

    // playback
    player: Player,
    /// The volume before it was muted.
    muted_from: Option<f32>,
    /// The video playing, loading or paused.
    video: Option<Video>,
    /// The video asked for and not answered yet: its request's number, and where it's to start.
    asked: Option<(u64, Option<Duration>)>,
    /// How many videos have been asked for.
    asks: u64,
    /// Found, to be given to the player with the next frame, which has the window it plays in.
    found: Option<(crate::yt::Stream, Option<Duration>)>,
    /// What the watch page says about the video, or why it couldn't be had.
    details: Option<Result<crate::browse::Details, String>>,
    /// The video's comments.
    talk: comments::Talk,
    /// The watch page's description, all of it rather than its start.
    description_open: bool,
    /// The sizes the video comes in, the largest first, and the largest wanted (0: as large
    /// as the network allows).
    qualities: Vec<crate::yt::Quality>,
    quality: u32,
    /// Searches and channels asked for, the latest used last, and how many times.
    lists: Vec<(Page, videos::List)>,
    list_asks: u64,
    /// Why the video can't play, shown in its place.
    video_error: Option<String>,
    /// How far a notch of the wheel, or Volume up / down, moves the volume, in percent.
    volume_step: u32,
    log_volume: bool,
    /// The screen stays on while a video plays unseen too.
    keep_screen_on: bool,
    seek_drag: Option<f32>,
    /// What goes with the video: subtitles, parts to skip and the like.
    along: next::Along,
    /// To play after it, before what YouTube relates; and what played before it.
    queue: Vec<Video>,
    /// The mix that plays, which goes on after the queue.
    mix: Option<mix::Mix>,
    /// Home's topic, and whether all there are show.
    topic: Option<(String, String)>,
    topics_open: bool,
    before: Vec<Video>,
    /// The next related video comes by itself.
    autoplay: bool,
    /// Subtitles are on, and the language last picked.
    captions: bool,
    caption_lang: String,
    /// The parts to skip, by `extras::KINDS`.
    skips: [bool; crate::extras::KINDS.len()],
    /// The picture is as wide as the window; made smaller to read what's under it.
    wider: bool,
    wide_reading: bool,
    /// The picture fills its place, its edges cut off.
    fill: bool,
    /// The picture's colours glow around it.
    ambient: bool,
    /// Louder and quieter videos play as loud as the rest.
    even: bool,
    /// The video starts over at its end.
    looping: bool,
    sleep: Option<next::Sleep>,
    /// How large subtitles are, as a multiple.
    caption_size: f32,
    /// How much the controls on the picture show.
    over_t: f32,
    /// The sidebar or the wide picture is on its way somewhere.
    sliding: bool,
    drawer: drawer::Drawer,
    /// The upright, short videos: the ones gone through, and which is up.
    shorts: shorts::Shorts,
    gestures: gestures::Gestures,
    /// Videos pointed at are got ready to play; the one pointed at, since when, and the last
    /// that was.
    get_ready: bool,
    /// When the video was asked for, until it plays; and the lines it last played in.
    timed: Option<std::time::Instant>,
    lines_seen: u32,
    /// The stream of the video pointed at and the sizes it comes in, for a player to load.
    at_hand: Option<(crate::yt::Stream, String)>,
    /// What the search box offers.
    suggest: suggest::Suggest,
    pointed: Option<(String, f64)>,
    warmed: Option<String>,
    /// The video plays on in the corner of the pages; put away for this one.
    corner: bool,
    corner_shut: bool,
    /// It was put there by hand, whatever the setting.
    corner_asked: bool,
    /// Which one: at the left, at the top.
    corner_at: [bool; 2],
    /// What a click or a key just did, and when.
    flashed: Option<(controls::Flash, f64)>,
    /// The mouse wheel over a seek bar: where it's seeking to until it rests.
    seek_wheel: seek_wheel::SeekWheel,
    /// The time left in place of the video's length beside a running time (click the time).
    time_left: bool,

    // navigation
    page: Page,
    back: Vec<Spot>,
    forward: Vec<Spot>,
    page_changed: f64,
    /// Room the page leaves at its top and bottom for glass it scrolls under.
    page_insets: [f32; 2],
    /// How far the page is scrolled.
    page_scrolled: f32,
    /// The page was gone to, not back or forward to: it's shown from its top.
    to_top: bool,
    search_text: String,
    search_focused: bool,
    account: account::Account,
    saving: downloads::Saving,
    /// What YouTube is told of the video that plays.
    watched: Option<viewing::Watched>,
    glow: glow::Glow,
    /// What's kept on this Mac: follows, history, likes and playlists.
    library: crate::library::Library,
    /// The new videos of the channels followed.
    news: yours::News,

    // visuals
    art_key: Option<String>,
    art_changed: f64,
    art_brightness: f32,
    /// The art the background is fading out from (see `art_blend_at`): each picture is
    /// dimmed for its own brightness until the fade is over.
    art_prev: FadingArt,
    accent: Color32,
    /// The accent being faded out from, as `accent` comes in with the background.
    accent_from: Color32,
    /// `art_blend_at` for this frame.
    art_blend: f32,
    /// Selected theme (see `preset.rs`).
    theme_id: String,
    /// Preset whose chrome (glass, corner radius) is installed in the egui style.
    chrome_applied: Option<String>,
    /// Light or dark pages (the app's own theme's; see `light_pages`).
    appearance: theme::Appearance,
    /// The theme's accent colour, the system's or the user's own.
    accent_source: AccentSource,
    /// The play button and volume slider in the accent colour, like the progress line.
    accent_controls: bool,
    anim_bg: bool,
    /// The animated background's speed and brightness, as multiples of the theme's.
    bg_speed: f32,
    bg_brightness: f32,
    /// How fast the interface animates, as a multiple of the theme's.
    anim_speed: f32,
    /// One colour behind the pages, instead of the video's picture or a gradient.
    flat_bg: bool,
    /// The colour, once picked. None uses the theme's own flat colour.
    flat_color: Option<egui::Color32>,
    /// Panels frost what's behind them, in themes that have them do so.
    glass_on: bool,
    /// Whether a mouse wheel's notches glide (#447). Touchpads scroll as before.
    smooth_scroll: bool,
    /// Playback and animations run at the screen's refresh rate, not 10 to 60 fps.
    high_refresh: bool,
    /// Whether scrolling with the trackpad pulls a page past its ends and springs it back (macOS only).
    rubber_band: bool,
    /// Center the search box in the top bar when there is room.
    centered_search_bar: bool,
    /// Background animation clock: advances only while a video plays, so pausing
    /// freezes the motion instead of jumping when resumed.
    bg_time: f64,
    last_frame: f64,
    /// Smooth scrolling: wheel distance still to be scrolled, or a touchpad coast.
    wheel: wheel::Glide,

    // the video's view, Settings
    /// The video is up, over the pages.
    watching: bool,
    /// Settings: open (a sheet over the page), the category on show, and what its search
    /// box is looking for.
    settings_open: bool,
    settings_tab: pages::SettingsTab,
    settings_query: String,
    /// In a narrow window, a category rather than the list of them.
    settings_page: bool,
    palette: palette::Palette,
    fullscreen: bool,
    /// The mini player: the window shrunk to a strip.
    mini: mini::Mini,
    hotkeys: hotkeys::State,
    /// Settings › Advanced › Export or Import: the file picked, handed over from its thread.
    settings_file: Arc<std::sync::Mutex<Option<settings_file::Picked>>>,
    /// Preferences just imported, saved again over the ones in use as the app restarts.
    imported: Option<std::collections::BTreeMap<String, String>>,
    toast: Option<(String, f64)>,

    // settings that take a restart
    /// The language picked in Settings (`None`: the system's), saved; this run shows
    /// [`crate::i18n::current`] until the next start.
    language: Option<String>,
    /// Settings › Network: the saved proxy setting (`proxy::active()` is this run's),
    /// the mode picked on the page, the custom address being typed, its error, and
    /// the last connection test (`Some(None)` while one runs).
    proxy_saved: crate::proxy::Setting,
    proxy_mode: crate::proxy::Setting,
    proxy_url: String,
    proxy_error: Option<String>,
    proxy_test: Arc<std::sync::Mutex<ProxyTest>>,
    /// Settings › Network › DNS: the saved DNS-over-HTTPS setting (`dns::active()` is this
    /// run's), the mode picked on the page, the custom DoH URL being typed, and its error.
    dns_saved: crate::dns::Setting,
    dns_mode: crate::dns::Setting,
    dns_url: String,
    dns_error: Option<String>,
    /// Settings › Advanced: draw with wgpu (Metal) from the next start (renderer.rs).
    wgpu_renderer: bool,
    /// Close and start again.
    restart_app: bool,

    // window
    /// The media controls' thumbnail as a local file (video id, `file://` path).
    media_cover: Arc<std::sync::Mutex<Option<(String, String)>>>,
    /// Settings › Window: the video in the OS's media controls, which take play and pause from there.
    media_controls: bool,
    /// Settings › Mini player: shrink the full window while another application is in
    /// front, and expand it again when the application itself is activated.
    auto_mini_on_focus_loss: bool,
    /// The mini player was opened automatically and should expand on application
    /// activation, unless the user interacted with the mini player to focus it.
    focus_mini_active: bool,
    focus_mini_interacted: bool,
    focus_mini_restore_at: Option<f64>,
    /// Focus went elsewhere: when to turn into the mini player if it hasn't come back.
    focus_mini_switch_at: Option<f64>,
    was_focused: bool,
    /// Clicking × hides the window to the menu bar's icon instead of quitting.
    close_to_tray: bool,
    /// Settings › General › Open when you sign in.
    autostart: crate::autostart::Start,
    /// Why the system's list of apps to start couldn't be changed, shown under the setting.
    autostart_error: Option<String>,
    /// A launch at sign-in that opens minimized or in the tray, until the first frame does it.
    start_hidden: Option<crate::autostart::Start>,
    /// Settings › Window › Keep the window on top: the full window's, not the mini player's.
    window_on_top: bool,
    /// When a tray click last showed or hid the window, so a double-click does it only once.
    tray_toggled: Option<std::time::Instant>,
    /// Settings › Appearance › App icon (`appicon::ALL` id).
    app_icon: &'static str,
    /// The tray icon, while "Close to tray" is on.
    tray: Option<crate::tray::Tray>,
    /// The tray icon couldn't be made: don't try again, × quits.
    tray_failed: bool,
    /// The window's title as last set (`sync_title`).
    window_title: String,
    /// × has hidden the window.
    in_tray: bool,
    /// Closing for real (Quit from the tray): don't hide.
    exiting: bool,
    /// Minimized, hidden in the tray, or out of sight behind other windows: nothing is drawn.
    window_hidden: bool,
    /// The full window is up but can't be seen: other windows cover it, or it's on
    /// another virtual desktop. Its geometry is still worth saving.
    occluded: bool,
    /// When the app last saved (`save_hidden`).
    last_saved: std::time::Instant,
    /// When the window was last hidden (`trim_hidden`).
    hidden_since: Option<std::time::Instant>,
    /// How far giving memory back has got while hidden.
    trim: Trim,
    /// eframe's saved window geometry ("window") from the last time it was visible.
    good_window: Option<String>,
    /// The sidebar is a narrow icon rail.
    sidebar_collapsed: bool,
    actions: Vec<Action>,
    dialog: Option<Dialog>,
    /// The one part of egui's memory that's saved (see `save`).
    zoom: f32,
}

/// The largest pictures that can be asked for; 0 is no limit.
const QUALITIES: [u32; 7] = [0, 2160, 1440, 1080, 720, 480, 360];

fn saved_theme(set: Option<String>, get: &dyn Fn(&str) -> Option<String>) -> String {
    // The old "Classic theme" switch is the Classic theme now.
    let id = set.or_else(|| get("default_theme").filter(|v| v == "1").map(|_| "classic".to_owned())).or_else(|| get("theme"));
    crate::preset::current_id(id.as_deref().unwrap_or(crate::preset::DEFAULT_ID)).to_owned()
}

impl App {
    pub fn new(backend: Backend, player: Player, ch: Channels, media: Option<Media>, bg: Option<Background>, storage: Option<&dyn eframe::Storage>, language: Option<String>) -> Self {
        let get = |k: &str| storage.and_then(|s| s.get_string(k));
        let on = |k: &str| get(k).is_some_and(|v| v == "1");
        let on_unless_off = |k: &str| get(k).is_none_or(|v| v == "1");
        // Dev hook: FLICK_FONT=<font name> tries a font without saving it.
        theme::set_font_choice(&dev_var("FLICK_FONT").map(str::to_owned).or_else(|| get("font")).unwrap_or_default());
        let app_icon = crate::appicon::load(backend.data_dir());
        crate::appicon::sync_bundle(app_icon, backend.data_dir());
        let wgpu_renderer = crate::renderer::load(backend.data_dir()) == crate::renderer::Renderer::Wgpu;
        let hotkeys = hotkeys::State::new(backend.data_dir());
        let autostart = crate::autostart::Start::from_key(&get("autostart").unwrap_or_default());
        let (mut library, read) = crate::library::Library::load(backend.data_dir());
        if read == crate::library::Read::New {
            // What Home listed before there was a history: when they were played wasn't kept.
            let recent: Vec<Video> = get("recent_videos").and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
            recent.into_iter().rev().for_each(|v| library.saw(v, 0));
        }
        let news = yours::News::load(backend.data_dir(), &library.follows);
        let mut app = Self {
            ch,
            media,
            awake: crate::awake::Awake::spawn(),
            bg,
            player,
            muted_from: None,
            video: None,
            asked: None,
            asks: 0,
            found: None,
            details: None,
            talk: Default::default(),
            description_open: false,
            qualities: Vec::new(),
            quality: get("quality").and_then(|v| v.parse().ok()).filter(|q| *q <= 4320).unwrap_or(0),
            lists: Vec::new(),
            list_asks: 0,
            video_error: None,
            volume_step: get("volume_step").and_then(|v| v.parse().ok()).filter(|s| volume_wheel::STEPS.contains(s)).unwrap_or(volume_wheel::DEFAULT_STEP),
            log_volume: on_unless_off("log_volume"),
            keep_screen_on: on("keep_screen_on"),
            seek_drag: None,
            along: Default::default(),
            queue: get("queue").and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default(),
            mix: None,
            topic: None,
            topics_open: false,
            before: Vec::new(),
            autoplay: on("autoplay"),
            captions: on("captions"),
            caption_lang: get("caption_lang").filter(|l| !l.is_empty()).unwrap_or_else(|| "en".into()),
            // Sponsors, unless told otherwise.
            skips: get("skips").map_or([true, false, false, false, false], |v| std::array::from_fn(|i| v.as_bytes().get(i) == Some(&b'1'))),
            wider: on("wider"),
            wide_reading: false,
            fill: on("fill"),
            ambient: on_unless_off("ambient"),
            even: on_unless_off("stable_volume"),
            looping: false,
            sleep: None,
            caption_size: get("caption_size").and_then(|v| v.parse().ok()).filter(|s| controls::CAPTION_SIZES.contains(s)).unwrap_or(1.0),
            over_t: 0.0,
            sliding: false,
            drawer: Default::default(),
            shorts: shorts::Shorts::new(on_unless_off("shorts"), on("shorts_auto")),
            gestures: Default::default(),
            get_ready: on_unless_off("get_ready"),
            timed: None,
            lines_seen: 0,
            at_hand: None,
            suggest: suggest::Suggest::load(get("searches")),
            pointed: None,
            warmed: None,
            corner: on_unless_off("corner"),
            corner_shut: false,
            corner_asked: false,
            corner_at: [on("corner_left"), on("corner_top")],
            flashed: None,
            seek_wheel: Default::default(),
            time_left: on("time_left"),
            page: Page::Home,
            back: Vec::new(),
            forward: Vec::new(),
            page_changed: 0.0,
            page_insets: [0.0, 0.0],
            page_scrolled: 0.0,
            to_top: false,
            search_text: String::new(),
            search_focused: false,
            account: account::Account::load(&get),
            saving: downloads::Saving::load(&backend, &get),
            watched: None,
            glow: Default::default(),
            library,
            news,
            art_key: None,
            art_changed: -10.0,
            art_brightness: 0.0,
            art_prev: FadingArt::default(),
            accent: theme::RED,
            accent_from: theme::RED,
            art_blend: 1.0,
            // Dev hook: FLICK_THEME=<preset id> tries a theme without saving it.
            theme_id: saved_theme(std::env::var("FLICK_THEME").ok(), &get),
            chrome_applied: None,
            // Dev hook: FLICK_APPEARANCE=light|dark|system tries a mode without saving it.
            appearance: theme::Appearance::from_key(&dev_var("FLICK_APPEARANCE").map(str::to_owned).or_else(|| get("appearance")).unwrap_or_default()),
            accent_source: AccentSource::from_key(&get("custom_accent").unwrap_or_default()),
            accent_controls: on("accent_controls"),
            anim_bg: on_unless_off("anim_bg"),
            bg_speed: shell::load_factor(get("bg_speed"), shell::BG_SPEED),
            bg_brightness: shell::load_factor(get("bg_brightness"), shell::BG_BRIGHTNESS),
            anim_speed: shell::load_anim_speed(get("anim_speed")),
            flat_bg: on("flat_bg"),
            flat_color: get("flat_color").as_deref().and_then(crate::preset::hex),
            glass_on: on_unless_off("glass_on"),
            smooth_scroll: on_unless_off("smooth_scroll"),
            high_refresh: on("high_refresh"),
            rubber_band: on_unless_off("rubber_band"),
            centered_search_bar: on("centered_search_bar"),
            bg_time: 0.0,
            last_frame: 0.0,
            wheel: Default::default(),
            watching: false,
            settings_open: false,
            settings_tab: Default::default(),
            settings_query: String::new(),
            settings_page: false,
            palette: Default::default(),
            // Dev hook: the full screen layout, leaving the window where it is.
            fullscreen: dev_var("FLICK_FAKE_FULLSCREEN").is_some(),
            mini: mini::Mini::load(get),
            hotkeys,
            settings_file: Default::default(),
            imported: None,
            toast: None,
            language,
            proxy_saved: crate::proxy::active().clone(),
            proxy_mode: crate::proxy::active().clone(),
            proxy_url: match crate::proxy::active() {
                crate::proxy::Setting::Custom(u) => u.clone(),
                _ => String::new(),
            },
            proxy_error: None,
            proxy_test: Default::default(),
            dns_saved: crate::dns::active().clone(),
            dns_mode: crate::dns::active().clone(),
            dns_url: match crate::dns::active() {
                crate::dns::Setting::Custom(u) => u.clone(),
                _ => String::new(),
            },
            dns_error: None,
            wgpu_renderer,
            restart_app: false,
            media_cover: Default::default(),
            media_controls: on_unless_off("media_controls"),
            auto_mini_on_focus_loss: on("auto_mini_on_focus_loss"),
            focus_mini_active: false,
            focus_mini_interacted: false,
            focus_mini_restore_at: None,
            focus_mini_switch_at: None,
            was_focused: false,
            close_to_tray: on("close_to_tray"),
            autostart,
            autostart_error: None,
            start_hidden: Some(autostart).filter(|s| crate::autostart::launched() && matches!(s, crate::autostart::Start::Minimized | crate::autostart::Start::Tray)),
            window_on_top: on("window_on_top"),
            tray_toggled: None,
            app_icon,
            tray: None,
            tray_failed: false,
            window_title: crate::NAME.to_owned(),
            in_tray: false,
            exiting: false,
            window_hidden: false,
            occluded: false,
            last_saved: std::time::Instant::now(),
            hidden_since: None,
            trim: Trim::No,
            good_window: get("window"),
            sidebar_collapsed: on("sidebar_collapsed"),
            actions: Vec::new(),
            dialog: None,
            zoom: 1.0,
            backend,
        };
        next::load_places(get("places"));
        app.limit_quality();
        app.player.set_even(app.even);
        app.player.set_fill(app.fill);
        app.load_account();
        match read {
            crate::library::Read::Bad(Some(name)) => app.toast(crate::tr!("library-unread", name = name)),
            crate::library::Read::Bad(None) => app.toast(crate::tr!("library-locked")),
            _ => {}
        }
        // Dev hook: FLICK_PAGE=settings opens Settings.
        if dev_var("FLICK_PAGE") == Some("settings") {
            app.go(Page::Settings);
        }
        // Dev hook: FLICK_PLAY=<title>|<seconds>|<thumbnail> shows a made-up video, with no network.
        if let Some(v) = dev_var("FLICK_PLAY") {
            app.dev_play(v);
        }
        // The entry starts the copy that wrote it: point it at this one, in case it moved.
        if app.autostart != crate::autostart::Start::Off
            && crate::autostart::supported()
            && let Err(e) = crate::autostart::set(true)
        {
            log::warn!("open when signing in: {e:#}");
            app.autostart_error = Some(crate::tr!("settings-autostart-failed", error = format!("{e:#}")));
        }
        if let Some(m) = &mut app.media {
            m.set_enabled(app.media_controls);
        }
        app
    }

    // ---------------------------------------------------------------- navigation

    /// Enter in the search box: a link opens, anything else is searched for.
    fn open_typed(&mut self) {
        let text = self.search_text.trim();
        if text.is_empty() {
            return;
        }
        match crate::link::parse(text) {
            Some(link) => {
                self.search_text.clear();
                self.actions.push(Action::OpenLink(link));
            }
            None => {
                let page = Page::Search(text.to_owned(), Default::default());
                self.actions.push(Action::Go(page));
            }
        }
    }

    /// Where the window is now.
    fn spot(&self) -> Spot {
        Spot { page: self.page.clone(), video: self.video.clone().filter(|_| self.watching) }
    }

    /// Leaves `from` by a click: Back comes to it again, and there's nothing ahead any more.
    fn leave(&mut self, from: Spot) {
        if !self.back.last().is_some_and(|b| b.same(&from)) {
            self.back.push(from);
            if self.back.len() > SPOTS {
                self.back.remove(0);
            }
        }
        self.forward.clear();
    }

    /// Goes to one left before. What played there plays again, unless it still does.
    fn come_to(&mut self, to: Spot) {
        if to.page != self.page {
            self.page = to.page;
            self.page_changed = -1.0;
            self.page_shown();
        }
        match to.video {
            Some(v) if self.current_id() == Some(v.id.as_str()) => self.watching = true,
            Some(v) => self.play_here(v, None),
            None => self.watching = false,
        }
    }

    /// The search box says what the page is about.
    fn page_shown(&mut self) {
        match &self.page {
            Page::Search(q, _) => self.search_text.clone_from(q),
            _ => self.search_text.clear(),
        }
    }

    fn can_go_back(&self) -> bool {
        let here = self.spot();
        self.fullscreen || self.watching || self.settings_open || self.back.iter().any(|b| !b.same(&here))
    }

    fn go(&mut self, page: Page) {
        let from = self.spot();
        self.watching = false;
        self.drawer.close();
        // Settings opens over the page, which stays where it is.
        if page == Page::Settings {
            self.settings_open = true;
            self.settings_query.clear();
            return;
        }
        self.settings_open = false;
        self.to_top = true;
        if let Page::Search(q, _) = &page {
            self.suggest.searched(q);
        }
        if page == self.page && from.video.is_some() {
            // The page the video is over: Back brings the video up again.
            self.leave(from);
        } else if page != self.page {
            self.leave(from);
            self.page = page;
            self.page_changed = -1.0;
            self.page_shown();
        }
    }

    /// In full screen, back leaves it, as Esc does.
    fn nav_back(&mut self, ctx: &egui::Context) {
        if self.fullscreen {
            self.set_fullscreen(ctx, false);
        } else if self.settings_open {
            self.settings_open = false;
        } else {
            let here = self.spot();
            while self.back.last().is_some_and(|b| b.same(&here)) {
                self.back.pop();
            }
            // A video brought up from the corner goes back to the page it's over.
            let over = Spot { page: here.page.clone(), video: None };
            let to = if self.watching && self.back.last().is_none_or(|b| b.page != here.page) { Some(over) } else { self.back.pop() };
            if let Some(to) = to {
                self.forward.push(here);
                self.come_to(to);
            }
        }
    }

    fn nav_forward(&mut self) {
        let here = self.spot();
        while self.forward.last().is_some_and(|f| f.same(&here)) {
            self.forward.pop();
        }
        if let Some(to) = self.forward.pop() {
            self.settings_open = false;
            self.back.push(here);
            self.come_to(to);
        }
    }

    /// Where the "From file" accent colour is read from.
    fn accent_file(&self) -> std::path::PathBuf {
        self.backend.data_dir().join("accent.txt")
    }

    /// Where "From file" reads the rest of the colours from (and the accent, if it's there).
    fn theme_file(&self) -> std::path::PathBuf {
        self.backend.data_dir().join("theme.conf")
    }

    /// The theme file's colours, while "From file" is picked.
    fn file_theme(&self) -> theme::FileTheme {
        if self.accent_source == AccentSource::File { theme::file_theme(&self.theme_file()) } else { theme::FileTheme::default() }
    }

    /// The accent before `accent_color` deepens it for light pages.
    fn base_accent(&self) -> Color32 {
        match self.accent_source {
            AccentSource::Custom(c) => c,
            AccentSource::File => (self.file_theme().accent).or_else(|| theme::file_accent(&self.accent_file())).unwrap_or_else(|| self.look().accent(self.cover_accent())),
            AccentSource::Theme => self.look().accent(self.cover_accent()),
        }
    }

    /// The cover's accent, fading from the last cover's with the background.
    fn cover_accent(&self) -> Color32 {
        theme::lerp_color(self.accent_from, self.accent, self.art_blend)
    }

    fn accent_color(&self) -> Color32 {
        let c = self.base_accent();
        // A pale cover colour would barely show on light pages: deepen it.
        if theme::light() { theme::deepen(c, theme::bg(), 3.0) } else { c }
    }

    /// Whether pages draw light: Settings › Appearance › Mode, in any theme.
    fn light_pages(&self, ctx: &egui::Context) -> bool {
        // A theme file's background says which it is.
        if let Some(light) = theme::file_light() {
            return light;
        }
        self.appearance.is_light(ctx)
    }

    /// The active theme. Synced once per frame (`sync_look`), so this is a plain index, not a search.
    fn look(&self) -> &'static crate::preset::Preset {
        crate::preset::active()
    }

    fn sync_look(&self) {
        if crate::preset::active().id != self.theme_id {
            crate::preset::set_active(&self.theme_id);
        }
    }

    /// The accent and background to `art`, crossfading there.
    fn show_art(&mut self, art: crate::art::Art, now: f64) {
        // From what shows now: a fade still under way hands over from its middle.
        let blend = self.art_blend_at(now);
        self.accent_from = theme::lerp_color(self.accent_from, self.accent, blend);
        self.accent = art.accent;
        self.art_prev.hand_over(self.art_brightness, blend);
        self.art_brightness = art.brightness;
        if let Some(bg) = &self.bg {
            bg.set_art(art, blend);
        }
        self.art_changed = now;
        self.art_blend = 0.0;
    }

    /// How far the background is through its crossfade to the latest art, 0..1 eased.
    fn art_blend_at(&self, now: f64) -> f32 {
        let b = &self.look().background;
        theme::ease_in_out(((now - self.art_changed - b.crossfade_delay as f64) / b.crossfade_secs.max(0.05) as f64) as f32)
    }

    /// Height of the bottom player area (a floating bar leaves a margin around it).
    fn bar_height(&self) -> f32 {
        let c = &self.look().chrome;
        if c.player_bar == crate::preset::PlayerBar::Floating { c.bar_height + c.bar_margin[1] } else { c.bar_height }
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((without_urls(msg.into()), -1.0));
    }

    /// How long the toast stays before it fades.
    fn toast_hold(&self) -> f32 {
        self.look().app.toast_look.secs.max(1.5)
    }
}

/// Seconds on a clock that keeps going while the window is hidden. egui's
/// (`ctx.input(|i| i.time)`) stands still then, as only `logic` runs: this one is for what
/// must run out unseen (a toast, the switch to the mini player).
pub(super) fn clock() -> f64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64()
}

fn window_refocused(was_focused: &mut bool, focused: bool) -> bool {
    let previous = std::mem::replace(was_focused, focused);
    focused && !previous
}

#[derive(Clone, Copy)]
struct FocusChange {
    lost: bool,
    regained: bool,
    pointer_over: bool,
    now: f64,
}

#[derive(Clone, Copy)]
struct WindowAvailability {
    busy: bool,
    hidden: bool,
    fullscreen: bool,
}

const FOCUS_MINI_RESTORE_DELAY: f64 = 0.05;
/// How long focus stays away before the window turns into the mini player. A window
/// restored from minimized still reports the focus it lost then, for a frame or two.
const FOCUS_MINI_SWITCH_DELAY: f64 = 0.1;
/// A switch whose frame comes this much later waited behind a minimized window, where no
/// frames run, so the focus it saw is out of date: wait again.
const FOCUS_MINI_STALE: f64 = 0.5;

/// System file pickers open: they take focus from the window like another app would,
/// but the window should stay as it is behind them.
static PICKERS_OPEN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Runs a system file picker, which blocks until it's closed (call it off the UI thread).
pub(crate) fn picking<T>(pick: impl FnOnce() -> T) -> T {
    PICKERS_OPEN.fetch_add(1, Ordering::Relaxed);
    let picked = pick();
    PICKERS_OPEN.fetch_sub(1, Ordering::Relaxed);
    picked
}

fn auto_mini_allowed(
    enabled: bool,
    tray_interacting: bool,
    picker_open: bool,
) -> bool {
    enabled && !tray_interacting && !picker_open
}

fn focus_mini_request(
    enabled: bool,
    active: &mut bool,
    interacted: &mut bool,
    restore_at: &mut Option<f64>,
    switch_at: &mut Option<f64>,
    window: WindowAvailability,
    change: FocusChange,
) -> Option<bool> {
    if change.lost {
        *restore_at = None;
        *interacted = false;
        *switch_at = Some(change.now + FOCUS_MINI_SWITCH_DELAY);
    }
    if change.regained {
        *switch_at = None;
    }
    if let Some(at) = *switch_at {
        if !enabled || *active || window.busy || window.hidden || window.fullscreen {
            *switch_at = None;
        } else if change.now >= at + FOCUS_MINI_STALE {
            *switch_at = Some(change.now + FOCUS_MINI_SWITCH_DELAY);
        } else if change.now >= at {
            *switch_at = None;
            *active = true;
            return Some(true);
        }
    }
    if !*active {
        *restore_at = None;
        return None;
    }
    if change.regained {
        *restore_at = (!change.pointer_over).then_some(change.now + FOCUS_MINI_RESTORE_DELAY);
    }
    if restore_at.is_some_and(|at| change.now >= at) {
        *restore_at = None;
        if change.pointer_over {
            return None;
        }
        let keep_mini = std::mem::take(interacted);
        if !keep_mini {
            *active = false;
            return Some(false);
        }
    }
    None
}

impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        let [r, g, b, _] = Color32::from_rgba_unmultiplied(12, 12, 12, 180).to_normalized_gamma_f32();
        [r, g, b, 1.0]
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        pace::frame(ctx);
        // Before anything is timed this frame: toasts expire here.
        theme::set_anim_speed(ctx, self.anim_speed);
        theme::set_rubber_band(ctx, self.rubber_band);
        let now = ctx.input(|i| i.time);
        let wall = clock();
        let focused = ctx.input(|i| i.focused);
        let pointer_over = self.mini.clicks_activate() && ctx.input(|i| i.pointer.hover_pos()).is_some();
        let lost_focus = self.was_focused && !focused;
        let refocused = window_refocused(&mut self.was_focused, focused);
        let hidden = self.in_tray || ctx.input(|i| i.viewport().minimized == Some(true));
        let tray_interacting = crate::tray::interacting()
            || (self.tray.is_some() && ctx.input(|i| i.viewport().close_requested()));
        let auto_mini = auto_mini_allowed(self.auto_mini_on_focus_loss, tray_interacting, PICKERS_OPEN.load(Ordering::Relaxed) > 0);
        if let Some(on) = focus_mini_request(
            auto_mini,
            &mut self.focus_mini_active,
            &mut self.focus_mini_interacted,
            &mut self.focus_mini_restore_at,
            &mut self.focus_mini_switch_at,
            WindowAvailability {
                busy: self.mini.busy(),
                hidden,
                fullscreen: self.fullscreen,
            },
            FocusChange { lost: lost_focus, regained: refocused, pointer_over, now: wall },
        ) {
            self.mini.request(on);
        }
        for at in [self.focus_mini_restore_at, self.focus_mini_switch_at].into_iter().flatten() {
            ctx.request_repaint_after(Duration::from_secs_f64((at - wall).max(0.0)));
        }
        if tray_interacting && self.focus_mini_active {
            self.focus_mini_interacted = true;
        }
        self.sync_look();
        self.pump(ctx, frame, now);
        self.account_tick();
        self.follow(ctx);
        self.shorts_tick(ctx);
        self.tell_viewing();
        self.downloads_tick();
        self.save_library();
        hotkeys::poll(self, ctx);
        // The system's media controls follow the player however it changed.
        let (playing, loading) = (self.playing(), self.buffering());
        if let Some(m) = &mut self.media {
            m.sync(playing || loading, loading, self.player.position());
        }
        // No sleep while playing, and the screen stays on while the video is seen.
        let seen = !self.window_hidden && (self.watching || self.mini.showing() || controls::cornered(self));
        if let Some(a) = &mut self.awake {
            a.set(crate::awake::Keep::of(playing || loading, seen, self.keep_screen_on));
        }
        self.settings_file_picked(ctx, frame);
        for link in crate::deeplink::take() {
            // Opened with a link: that's what's wanted, not a hidden window.
            self.start_hidden = None;
            self.actions.push(Action::OpenLink(link));
        }
        for a in std::mem::take(&mut self.actions) {
            self.apply(a, now);
        }
        self.seek_wheel_rest(ctx, now);
        self.gesture_rest(ctx, now);
        if self.page_changed < 0.0 {
            self.page_changed = now;
        }
        // Dev hook: FLICK_FAKE_FULLSCREEN=<secs> lays out as full screen from then on, without touching the window.
        if let Some(t) = dev_var("FLICK_FAKE_FULLSCREEN").and_then(|v| v.parse::<f64>().ok()) {
            self.fullscreen = now >= t;
        }
        fit_window_to_monitor(ctx);
        // Dev hook: FLICK_MINI=<secs>[,<secs>…] switches between the mini player and the
        // full window at those times (FLICK_MINI=1: the mini player after a second).
        if let Some(v) = dev_var("FLICK_MINI") {
            let times: Vec<f64> = v.split(',').filter_map(|t| t.parse().ok()).collect();
            let id = egui::Id::unique("dev-mini");
            let done: usize = ctx.data(|d| d.get_temp(id)).unwrap_or(0);
            if let Some(&t) = times.get(done) {
                if now >= t {
                    ctx.data_mut(|d| d.insert_temp(id, done + 1));
                    self.mini.request(done.is_multiple_of(2));
                } else {
                    ctx.request_repaint_after(Duration::from_secs_f64((t - now).min(0.2)));
                }
            }
        }
        if let Some(on) = self.mini.take_request() {
            self.set_mini(ctx, on, now);
        }
        self.mini.tick(ctx, now, self.fullscreen);
        // Not over a system file picker, which is an ordinary window.
        let picking = PICKERS_OPEN.load(Ordering::Relaxed) > 0;
        self.mini.sync_full_level(ctx, self.window_on_top && !picking, self.in_tray);
        self.mini.snap_after_swipe(ctx, frame, now);
        #[cfg(target_os = "macos")]
        {
            self.mini.sync_shape(frame);
            self.mini.sync_spaces(frame);
        }
        self.tray_window(ctx);
        crate::tray::finish_interaction();
        #[cfg(target_os = "macos")]
        {
            self.mini.sync_click_activation(ctx, frame);
            self.mac_window(ctx);
        }
        self.sync_title(ctx);
        let minimized = ctx.input(|i| i.viewport().minimized == Some(true));
        // Only the full window: the mini player is small and kept in sight, and switching
        // to or from it changes the window under the check. One about to turn into it (focus
        // went to a window that may cover it) waits for that.
        let shown = !self.in_tray && !minimized && !self.mini.busy() && self.focus_mini_switch_at.is_none();
        self.occluded = shown && ctx.input(|i| i.viewport().occluded == Some(true));
        self.window_hidden = self.in_tray || minimized || self.occluded;
        self.save_hidden(ctx, frame);
        self.trim_hidden(ctx);
        // Toasts go by `clock`: they run out with the window hidden too.
        let hold = f64::from(self.toast_hold()) + theme::secs(0.4);
        if let Some((_, t)) = &mut self.toast {
            if *t < 0.0 {
                *t = wall;
            } else if wall - *t > hold {
                self.toast = None;
            }
        }
        // Frame pacing: idle costs nothing. Apple's player draws the video by itself, so while
        // one plays these frames are only for the seek bar, the time and a drifting background:
        // ~30 fps with something moving, 10 with a still page, 4 while loading. Each egui frame
        // re-lays-out the UI, so frame rate is the main CPU cost.
        let up = self.watching && self.video.is_some();
        let progress = theme::anim_bool_timed(ctx, "np-open", up, self.look().app.np_open_secs).min(1.0);
        let moving = (up && progress < 1.0) || (!up && progress > 0.0);
        pace::set_moving(moving || std::mem::take(&mut self.sliding));
        if self.window_hidden {
            // Nothing to draw, only the media controls and a video ending to keep up with.
            if playing || loading {
                ctx.request_repaint_after(Duration::from_secs(1));
            }
        } else if moving || playing {
            // A Short's view has nothing that drifts: the player draws the video by itself.
            let still = !moving && !self.mini.busy() && (up && self.shorts.on || !shell::browse_moves(self));
            pace::repaint_after(ctx, pace::playback_gap(self.high_refresh, still));
        } else if loading {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.shortcuts(&ctx);
        // Full screen is the video's: whatever closes it leaves full screen too, or the window
        // would stay full screen with nothing in it (#239).
        if self.fullscreen && !(self.watching && self.video.is_some()) && dev_var("FLICK_FAKE_FULLSCREEN").is_none() {
            self.set_fullscreen(&ctx, false);
        }
        crate::shader::set_glass_on(self.glass_on);
        let now = ctx.input(|i| i.time);
        // In the tray, or minimized: nothing would be seen, so nothing is drawn. eframe skips
        // a minimized window itself, but not one hidden in the tray, and would otherwise draw
        // the whole window for every frame the player asks for. The bookkeeping is in `logic`.
        if self.window_hidden {
            if self.trim == Trim::Paint {
                // This frame is painted for it: the textures go now, not when the window's back.
                if let Some(gl) = frame.gl() {
                    crate::shader::shrink_glass(gl);
                }
                self.trim = Trim::Done;
            }
            return;
        }
        let screen = ctx.content_rect();

        self.sync_look();
        self.art_blend = self.art_blend_at(now);
        if self.art_blend < 1.0 {
            // The crossfade to new art (and its accent) finishes even while paused.
            ctx.request_repaint_after(Duration::from_millis(33));
        }
        let look = self.look();
        // A spring's overshoot isn't for this: it would say "covered" before it is.
        let np = theme::anim_bool_timed(&ctx, "np-open", self.watching && self.video.is_some(), look.app.np_open_secs).min(1.0);
        // The pages keep their mode while the video slides over them. Its view is dark;
        // once it's most of the way up, so are the player bar and what opens over it.
        theme::set_file_theme(&ctx, self.file_theme());
        let light = self.light_pages(&ctx) && !self.fullscreen;
        let bar_light = light && np < 0.5;
        theme::set_mode(&ctx, light);
        // The mini player, or nothing but the background while the window changes size.
        let layout = self.mini.layout(&ctx);
        #[cfg(target_os = "linux")]
        theme::sync_window_theme(&ctx, self.light_pages(&ctx));
        // The installed fonts arrived: the theme's can be loaded now. Not the first frame,
        // which is applying anyway and adds a texture loader.
        if self.chrome_applied.is_some() && theme::fonts_became_ready() {
            self.chrome_applied = Some(String::new());
        }
        // By where it's kept, not by id: an installed theme replaced by a newer version of
        // itself keeps its id, and is another theme to apply.
        let chrome = format!("{look:p}");
        if self.chrome_applied.as_deref() != Some(chrome.as_str()) {
            if self.chrome_applied.is_none() {
                ctx.add_texture_loader(Arc::new(crate::images::Textures::default()));
            }
            theme::apply_chrome(&ctx, look);
            self.chrome_applied = Some(chrome);
        }
        let accent = self.accent_color();
        ctx.data_mut(|d| d.insert_temp(egui::Id::unique("accent"), accent));
        // The file can change with nothing else going on here.
        if self.accent_source == AccentSource::File {
            ctx.request_repaint_after(Duration::from_secs(2));
        }
        let app_style = &look.app;
        // Once the video has slid all the way up it hides everything but the player
        // bar, so the pages and the full-screen background under it aren't drawn.
        let covered = !self.fullscreen && np >= 1.0;
        titlebar::set_fullscreen(&ctx, self.fullscreen);
        titlebar::sync(&ctx, layout == mini::Layout::Full);
        dev::dev_probe(&ctx);
        if layout != mini::Layout::Full {
            shell::background(self, ui, screen, now);
            if layout == mini::Layout::Mini {
                // Dark, as the video's own view is.
                theme::set_mode(&ctx, false);
                mini::strip(self, ui, now);
                theme::set_mode(&ctx, light);
                shell::toast(self, &ctx);
                self.mini.fade_in(&ctx, now, shell::base_color(self));
            } else {
                self.player.show_at(None);
            }
            self.gesture_after(&ctx);
            dev_screenshot(&ctx, now);
            return;
        }
        // The video all the way up paints over all of it, under the player bar too.
        if np >= 1.0 {
            // Not drawn, but its own backdrop runs on the same clock.
            shell::background_clock(self, now);
        } else {
            shell::background(self, ui, screen, now);
        }
        if !self.fullscreen && !covered {
            // The top of the window, down to the search box's row: what's on it comes after.
            titlebar::drag_area_over_search(ui, egui::Rect::from_min_size(screen.min, egui::vec2(screen.width(), titlebar::HEIGHT)), "main");
        }
        let mut floating_slot = None;
        // The sidebar goes down beside a floating bar: the bar's panel comes after it then.
        let beside_bar = app_style.sidebar_full_height && look.chrome.player_bar == crate::preset::PlayerBar::Floating && !self.fullscreen && !covered;
        // What of the sidebar is below the Settings sheet's region.
        let mut side_foot = None;
        // The video's view has its own controls, on the picture, and covers the bar.
        if !self.fullscreen && !covered && !beside_bar {
            let pages = theme::set_mode(&ctx, bar_light);
            let floating = look.chrome.player_bar == crate::preset::PlayerBar::Floating;
            let bar_alpha = app_style.bar_alpha.clamp(0.0, 1.0);
            let frame = if floating {
                let [x, y] = look.chrome.bar_margin;
                egui::Frame::new().inner_margin(egui::Margin { left: x as i8, right: x as i8, top: 0, bottom: y as i8 })
            } else {
                let fill = match look.chrome.bar_np_alpha.filter(|_| self.watching) {
                    Some(a) => theme::shade(a),
                    None => shell::bar_fill(shell::flat_bar_color(self), look, bar_alpha),
                };
                let mut f = egui::Frame::new().fill(fill);
                if (app_style.bar_border || look.chrome.bar_border_alpha.is_some()) && (look.chrome.bar_np_border || !self.watching) && !look.chrome.bar_edge_top {
                    f = f.stroke(egui::Stroke::new(1.0, theme::glass(look.chrome.bar_border_alpha.unwrap_or(0.1))));
                }
                f
            };
            egui::Panel::bottom("player").resizable(false)
                .exact_size(self.bar_height())
                .frame(frame)
                .show_separator_line(false)
                .show(ui, |ui| {
                    if bar_light != light {
                        ui.style_mut().visuals = ctx.global_style().visuals.clone();
                    }
                    if floating {
                        // Drawn over the page once that's down, for it to frost.
                        floating_slot = Some(ui.max_rect());
                        return;
                    }
                    bar::player_bar(self, ui, now);
                });
            theme::set_mode(&ctx, pages);
        }
        if self.fullscreen || covered {
            shell::sidebar_resize_settle(self, &ctx);
        }
        if !self.fullscreen && !covered {
            use crate::preset::SidebarStyle;
            let side_alpha = app_style.sidebar_alpha.clamp(0.0, 1.0);
            // Clear over the top of a page, filling in as it scrolls.
            let side_alpha = if app_style.nav_item.scroll_fill { side_alpha * (self.page_scrolled / 40.0).clamp(0.0, 1.0) } else { side_alpha };
            // The logo's row is 32 points tall.
            // On macOS the window controls and sidebar toggle occupy the row above it.
            let below = if cfg!(target_os = "macos") { titlebar::HEIGHT as i8 } else { 0 };
            let side_margin = egui::Margin { left: 14, right: 14, top: titlebar::top_margin(16, 32.0) + below, bottom: 16 };
            let border = egui::Stroke::new(if app_style.sidebar_border > 0.0 { 1.0 } else { 0.0 }, theme::glass(app_style.sidebar_border));
            let sideframe = match app_style.sidebar {
                SidebarStyle::Glass => egui::Frame::new().fill(theme::panel(side_alpha)).inner_margin(side_margin),
                SidebarStyle::Transparent => egui::Frame::new().inner_margin(side_margin),
                SidebarStyle::Solid => egui::Frame::new().fill(look.solid()).stroke(border).inner_margin(side_margin),
                SidebarStyle::Floating => egui::Frame::new()
                    .fill(theme::panel(side_alpha.max(0.3)))
                    .stroke(egui::Stroke::new(1.0, theme::glass_panel(0.08)))
                    .corner_radius(egui::CornerRadius::same(theme::panel_radius().max(12)))
                    .outer_margin(egui::Margin { left: 10, right: 4, top: 10 + below, bottom: 10 })
                    .inner_margin(egui::Margin::symmetric(12, 14)),
            };
            // As wide as it's drawn: the rail's width once collapsed.
            let full_side = shell::sidebar_w(self, &ctx);
            let collapse = shell::sidebar_collapse(self, &ctx);
            let side_w = full_side - (full_side - shell::rail_w(self)) * collapse;
            let side = egui::Panel::left("nav").resizable(false)
                .exact_size(side_w)
                .frame(sideframe)
                .show_separator_line(false)
                .show(ui, |ui| {
                    if let (Some([a, px]), Some(bg)) = (app_style.nav_item.cover_tint.filter(|_| !light && !self.flat_bg), self.bg.as_ref()) {
                        // The cover's blur showing through the top of the sidebar, fading out.
                        let r = ui.max_rect().expand2(egui::vec2(14.0, 0.0));
                        let band = egui::Rect::from_min_size(egui::pos2(r.left(), screen.top()), egui::vec2(r.width(), px));
                        let b = &look.background;
                        bg.paint(&ui.painter().with_clip_rect(band), screen, crate::shader::Params { time: 0.0, blend: self.art_blend, intensity: 0.0, saturation: b.saturation, dim: a, dim_prev: a, scale: b.scale, contrast: 1.0, dither: b.dither, rotate: 0.0, alpha: 1.0 });
                        shell::vgradient(ui.painter(), band, Color32::TRANSPARENT, shell::base_color(self));
                    }
                    shell::sidebar(self, ui, false)
                });
            // Once it's all the way open, and Now Playing isn't over it: its edge drags.
            if collapse < 0.01 && !shell::is_rail(self) && (np == 0.0 || shell::sidebar_resizing(&ctx)) {
                shell::sidebar_resize_handle(self, &ctx, side.response.rect - sideframe.outer_margin);
            } else {
                shell::sidebar_resize_settle(self, &ctx);
            }
            if beside_bar {
                let [x, y] = look.chrome.bar_margin;
                let r = egui::Panel::bottom("player").resizable(false)
                    .exact_size(self.bar_height())
                    .frame(egui::Frame::new().inner_margin(egui::Margin { left: x as i8, right: x as i8, top: 0, bottom: y as i8 }))
                    .show_separator_line(false)
                    .show(ui, |ui| ui.max_rect())
                    .inner;
                // Now playing covers the sidebar: as it opens, the bar goes where it is without one.
                let slot = r.with_min_x(r.left() - side.response.rect.width());
                floating_slot = Some(shell::floating_rect_beside(look, slot, r.left()).lerp_towards(&shell::floating_rect(look, slot), np));
                side_foot = Some(side.response.rect.with_min_y(screen.bottom() - self.bar_height()));
            }
            let sheet = app_style.sheet.map_or((Color32::TRANSPARENT, 0), |[a, r]| (theme::glass(a), r as u8));
            let _content = egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(sheet.0).corner_radius(egui::CornerRadius { nw: sheet.1, ne: 0, sw: 0, se: 0 }).inner_margin(egui::Margin { left: 28, right: 0, top: titlebar::top_margin(14, 42.0), bottom: 0 }))
                .show(ui, |ui| {
                    let glass = crate::shader::glass_ready() && !light;
                    let under_top = glass && app_style.glass.top_bar.is_some();
                    let under_bar = glass && app_style.glass.bar.is_some() && floating_slot.is_some();
                    // The page is one place in either arrangement, so where it's scrolled to (and
                    // the rest of what it remembers) stays when a theme switches between them.
                    let page_id = egui::Id::unique("main-page");
                    if !under_top && !under_bar {
                        self.page_insets = [0.0, 0.0];
                        let back = shell::top_bar(self, ui);
                        ui.add_space(6.0);
                        ui.scope_builder(egui::UiBuilder::new().scope_id(page_id), |ui| pages::page(self, ui, now));
                        return back;
                    }
                    // The page first, running under the glass, then what's over it.
                    let panel = ui.max_rect();
                    let row_h = app_style.search_look.height.max(42.0) + 6.0;
                    let top = if under_top { screen.top() } else { panel.top() + row_h };
                    let bottom = if under_bar { screen.bottom() } else { panel.bottom() };
                    let page_rect = egui::Rect::from_min_max(egui::pos2(panel.left(), top), egui::pos2(panel.right(), bottom));
                    self.page_insets = [if under_top { panel.top() + row_h - screen.top() } else { 0.0 }, if under_bar { self.bar_height() } else { 0.0 }];
                    let mut page_ui = ui.new_child(egui::UiBuilder::new().scope_id(page_id).max_rect(page_rect));
                    // Clipped at the panel's own left edge, not the page's: a cover's shadow
                    // spreads into the margin there, as it does without the glass.
                    page_ui.set_clip_rect(page_rect.with_min_x(ui.clip_rect().left()));
                    pages::page(self, &mut page_ui, now);
                    if under_top {
                        // Dragging the window still works over what's scrolled up there.
                        titlebar::drag_area_over_search(ui, egui::Rect::from_min_size(screen.min, egui::vec2(screen.width(), titlebar::HEIGHT)), "main-over");
                    }
                    let mut row = ui.new_child(egui::UiBuilder::new().max_rect(panel));
                    row.set_clip_rect(egui::Rect::from_min_max(screen.min, panel.max));
                    shell::top_bar(self, &mut row)
                });
            #[cfg(target_os = "macos")]
            {
                let open_right = side.response.rect.left() + full_side - f32::from(sideframe.outer_margin.right);
                let r = titlebar::sidebar_button_rect(&ctx, open_right, _content.inner, collapse);
                shell::macos_sidebar_button(self, ui, r);
            }
        }
        if let Some(r) = floating_slot {
            let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(r));
            bar.set_clip_rect(screen);
            let pages = theme::set_mode(&ctx, bar_light);
            if bar_light != light {
                bar.style_mut().visuals = ctx.global_style().visuals.clone();
            }
            shell::floating_bar(self, &mut bar, r, now);
            theme::set_mode(&ctx, pages);
        }
        // Settings, over the pages; the player bar below it stays in reach. The video
        // opening over it closes it.
        if self.watching {
            self.settings_open = false;
        }
        let under_bar = if self.fullscreen { 0.0 } else { self.bar_height() };
        pages::settings_sheet(self, &ctx, screen.with_max_y(screen.bottom() - under_bar));
        // A click on the sidebar closes it all the way down, beside the bar too.
        if let Some(r) = side_foot.filter(|_| self.settings_open) {
            let area = egui::Area::new(egui::Id::unique("settings-side-foot")).order(egui::Order::Middle).fixed_pos(r.min).constrain(false);
            ctx.move_to_top(area.layer());
            if area.show(&ctx, |ui| ui.allocate_rect(r, egui::Sense::click()).clicked()).inner {
                self.settings_open = false;
            }
        }
        if np > 0.001 {
            theme::set_mode(&ctx, false);
            watch::overlay(self, &ctx, np, now);
            if np >= 1.0 {
                drawer::show(self, &ctx, now);
            }
        } else if controls::cornered(self) {
            theme::set_mode(&ctx, false);
            controls::corner(self, &ctx, now);
        } else {
            self.player.show_at(None);
        }
        if !self.watching {
            self.drawer.close();
            self.gestures.stage = None;
            self.player.show_aside(None);
        }
        self.warm_pointed(&ctx, now);
        self.gesture_after(&ctx);
        theme::set_mode(&ctx, bar_light);
        self.draw_dialog(&ctx);
        palette::show(self, &ctx);
        hotkeys::capture_dialog(self, &ctx);
        shell::toast(self, &ctx);

        // Full screen may have come or gone this frame, and the buttons go with it.
        // Back from the mini player.
        self.mini.fade_in(&ctx, now, shell::base_color(self));

        dev_screenshot(&ctx, now);
        // Last, so it wins over whatever pointer a hover asked for.
        pointer_hide::after_frame(&ctx, self.fullscreen, now);
        // Next frame's root starts from the pages' mode.
        theme::set_mode(&ctx, light);
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.zoom = ctx.zoom_factor();
        dev::dev_script(ctx, raw);
        if self.focus_mini_active
            && self.mini.clicks_activate()
            && raw.events.iter().any(|e| matches!(e, egui::Event::PointerButton { pressed: true, .. }))
        {
            self.focus_mini_interacted = true;
        }
        pointer_hide::note_input(ctx, &raw.events);
        // Dev hook: FLICK_LOG_WHEEL=1 logs the wheel events the window sends.
        if dev_var("FLICK_LOG_WHEEL").is_some() {
            for e in raw.events.iter().filter(|e| matches!(e, egui::Event::MouseWheel { .. })) {
                log::info!("wheel t={:.3} {e:?}", raw.time.unwrap_or(0.0));
            }
        }
        // A two-finger swipe over the mini player owns the gesture before the playback controls.
        self.mini.swipe_input(ctx, raw);
        // Ahead of smooth scrolling: the wheel over the video sets the volume, and over a seek
        // bar seeks, rather than scrolls.
        let bars = std::mem::take(&mut self.seek_wheel.drawn);
        self.gesture_input(ctx, raw, &bars);
        self.seek_by_wheel(ctx, &mut raw.events, raw.time.unwrap_or(0.0));
        let viewport_h = raw.screen_rect.map_or(800.0, |r| r.height());
        self.wheel.smooth = self.smooth_scroll;
        if self.wheel.filter(&mut raw.events, raw.time.unwrap_or(0.0), raw.predicted_dt, viewport_h) {
            ctx.request_repaint();
        }
        frame_pace(raw, self.high_refresh);
    }

    /// egui's memory is ~200 KB of scroll offsets and text cursors, written every 30 s
    /// and parsed at every launch. Nothing needs it back but the zoom, saved in `save`.
    fn persist_egui_memory(&self) -> bool {
        false
    }

    /// Hidden, the app saves by itself (`save_hidden`). eframe would also write a made-up
    /// window size (in the tray or minimized) that `save` puts back, rewriting the file
    /// every time with nothing changed. Closing still saves.
    fn auto_save_interval(&self) -> Duration {
        if self.window_hidden { Duration::MAX } else { AUTO_SAVE }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.save_to(storage);
        self.last_saved = std::time::Instant::now();
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let Some(last) = self.viewing_over() {
            self.backend.say_last(last);
        }
        self.player.stop();
        if let (Some(bg), Some(gl)) = (&self.bg, gl) {
            bg.destroy(gl);
        }
        if self.restart_app {
            relaunch();
        }
    }
}

/// How often eframe saves while the window shows.
const AUTO_SAVE: Duration = Duration::from_secs(30);

impl App {
    /// The video pointed at for a moment is likely the next one played: its stream is asked
    /// for, so a click has only to play it. So is the one that comes by itself, near the end.
    fn warm_pointed(&mut self, ctx: &egui::Context, now: f64) {
        const MOMENT: f64 = 0.4;
        let at = ctx.data_mut(|d| d.remove_temp::<String>(egui::Id::unique("pointed-at")));
        if !self.get_ready {
            return;
        }
        let since = match (&at, &self.pointed) {
            (Some(id), Some((was, since))) if id == was => *since,
            _ => now,
        };
        self.pointed = at.map(|id| (id, since));
        let mut id = None;
        if let Some((pointed, _)) = &self.pointed {
            if now - since >= MOMENT {
                id = Some(pointed.clone());
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64(MOMENT - (now - since) + 0.01));
            }
        } else if self.playing() && self.length() > 0.0 && self.length() - self.shown_position() < 20.0 && self.goes_on() {
            id = self.upcoming().map(|v| v.id.clone());
        }
        if let Some(id) = id.filter(|id| self.warmed.as_ref() != Some(id) && self.current_id() != Some(id)) {
            self.warmed = Some(id.clone());
            self.backend.request(crate::backend::Req::Ahead { id, sizes: true });
        }
    }

    /// Saves while the window is hidden. eframe saves only on frames it draws, none of
    /// which run then, so something changed meanwhile (from the tray, media keys, a remote)
    /// would wait for the window to come back. Saved here instead, a while after the
    /// frame that may have changed it: frames run hidden only when something happens.
    /// The file is written only when something in it changed.
    fn save_hidden(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if !self.window_hidden {
            return;
        }
        let left = AUTO_SAVE.saturating_sub(self.last_saved.elapsed());
        if !left.is_zero() {
            ctx.request_repaint_after(left);
            return;
        }
        let Some(storage) = frame.storage_mut() else { return };
        eframe::App::save(self, storage);
        storage.flush();
        // Playing, the place in the song moves on with no frame to save it: come back
        // for it in a while. Paused, nothing changes until something wakes a frame.
        if self.playing() {
            ctx.request_repaint_after(AUTO_SAVE);
        }
    }

    /// Everything the app keeps between runs, written to `storage`.
    fn save_to(&mut self, storage: &mut dyn eframe::Storage) {
        // Where eframe reads it back from, before it sizes the window: the saved size is
        // in points at this zoom. Everything else in egui's memory starts fresh.
        storage.set_string("egui", format!("(options:(zoom_factor:{:?}))", self.zoom));
        if std::env::var_os("FLICK_MUTE").is_none() {
            storage.set_string("volume", self.player.volume().to_string());
        }
        for (key, on) in [
            ("log_volume", self.log_volume),
            ("keep_screen_on", self.keep_screen_on),
            ("time_left", self.time_left),
            ("autoplay", self.autoplay),
            ("captions", self.captions),
            ("wider", self.wider),
            ("fill", self.fill),
            ("ambient", self.ambient),
            ("stable_volume", self.even),
            ("get_ready", self.get_ready),
            ("shorts", self.shorts.show),
            ("shorts_auto", self.shorts.auto),
            ("corner_left", self.corner_at[0]),
            ("corner_top", self.corner_at[1]),
            ("tell_youtube", self.account.tell),
            ("corner", self.corner),
            ("accent_controls", self.accent_controls),
            ("anim_bg", self.anim_bg),
            ("flat_bg", self.flat_bg),
            ("glass_on", self.glass_on),
            ("smooth_scroll", self.smooth_scroll),
            ("high_refresh", self.high_refresh),
            ("rubber_band", self.rubber_band),
            ("centered_search_bar", self.centered_search_bar),
            ("media_controls", self.media_controls),
            ("auto_mini_on_focus_loss", self.auto_mini_on_focus_loss),
            ("close_to_tray", self.close_to_tray),
            ("window_on_top", self.window_on_top),
            ("sidebar_collapsed", self.sidebar_collapsed),
        ] {
            storage.set_string(key, if on { "1" } else { "0" }.to_owned());
        }
        storage.set_string("searches", self.suggest.saved());
        storage.set_string("quality", self.quality.to_string());
        storage.set_string("caption_size", self.caption_size.to_string());
        storage.set_string("account", self.account.who.as_ref().and_then(|w| serde_json::to_string(w).ok()).unwrap_or_default());
        storage.set_string("accounts", serde_json::to_string(&self.account.others).unwrap_or_default());
        storage.set_string("caption_lang", self.caption_lang.clone());
        storage.set_string("skips", self.skips.iter().map(|s| if *s { '1' } else { '0' }).collect());
        storage.set_string("queue", serde_json::to_string(&self.queue).unwrap_or_default());
        storage.set_string("places", next::save_places());
        storage.set_string("download_dir", self.saving.dir.as_ref().map(|d| d.display().to_string()).unwrap_or_default());
        storage.set_string("volume_step", self.volume_step.to_string());
        // In the library now.
        storage.set_string("recent_videos", String::new());
        self.save_library();
        storage.set_string("language", self.language.clone().unwrap_or_default());
        storage.set_string("autostart", self.autostart.key().to_owned());
        // eframe has just saved the window's geometry. Minimized or in the tray that's
        // 0×0 at -32000, which would reopen as a speck: keep the last real one instead.
        // Covered by other windows, it's where it is.
        if self.window_hidden && !self.occluded {
            if let Some(w) = &self.good_window {
                storage.set_string("window", w.clone());
            }
        } else {
            self.good_window = storage.get_string("window");
        }
        // In the mini player, the full window's place is the one to reopen at.
        self.mini.save(storage);
        if let Some(w) = self.mini.full_window() {
            storage.set_string("window", w.clone());
            self.good_window = Some(w);
        }
        if dev_var("FLICK_APPEARANCE").is_none() {
            storage.set_string("appearance", self.appearance.key().to_owned());
            storage.set_string("custom_accent", self.accent_source.key());
        }
        if std::env::var_os("FLICK_THEME").is_none() {
            storage.set_string("theme", self.theme_id.clone());
        }
        if dev_var("FLICK_FONT").is_none() {
            storage.set_string("font", theme::font_choice());
        }
        storage.set_string("bg_speed", format!("{:.2}", self.bg_speed));
        storage.set_string("bg_brightness", format!("{:.2}", self.bg_brightness));
        storage.set_string("anim_speed", shell::save_anim_speed(self.anim_speed));
        if let Some(c) = self.flat_color {
            storage.set_string("flat_color", format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b()));
        }
        for (k, v) in self.imported.iter().flatten() {
            storage.set_string(k, v.clone());
        }
    }
}

/// The pointer moving wakes a frame per event, up to the monitor's rate, and each of those
/// asks for more: frames wait for 60 fps unless the listener is doing something that wants
/// every frame (clicking, typing, scrolling, moving or resizing the window), or "High refresh rate" is on.
fn frame_pace(raw: &egui::RawInput, high_refresh: bool) {
    use egui::Event as E;
    struct State {
        last: Option<std::time::Instant>,
        geometry: Option<(Option<egui::Rect>, Option<egui::Rect>)>,
    }
    static STATE: std::sync::Mutex<State> = std::sync::Mutex::new(State { last: None, geometry: None });
    let mut state = STATE.lock().unwrap();
    let geometry = (raw.screen_rect, raw.viewport().outer_rect);
    let geometry_changed = state.geometry.replace(geometry).is_some_and(|g| g != geometry);
    let acting = geometry_changed
        || pace::moving()
        || raw.events.iter().any(|e| matches!(e, E::PointerButton { .. } | E::MouseWheel { .. } | E::Key { .. } | E::Text(_) | E::Ime(_) | E::Zoom(_) | E::Touch { .. }));
    if let Some(wait) = state.last.and_then(|l| pace::hold(high_refresh, acting, l.elapsed())) {
        std::thread::sleep(wait);
    }
    state.last = Some(std::time::Instant::now());
}

/// Start this exe again once this process has saved and exited.
fn relaunch() {
    if let Ok(exe) = std::env::current_exe() {
        crate::restart::start_after_exit(&exe, &[]);
    }
}

/// A restored window size can exceed the monitor (e.g. saved after maximizing),
/// leaving the player bar partly off-screen. Once at startup, maximize instead.
fn fit_window_to_monitor(ctx: &egui::Context) {
    let done = egui::Id::unique("fit-window-checked");
    if ctx.data(|d| d.get_temp::<bool>(done).unwrap_or(false)) {
        return;
    }
    if std::env::var_os("FLICK_BACKGROUND").is_some() {
        // eframe re-applies the saved (often maximized) window state regardless of the
        // builder, so push the test window off-screen here, before it's ever shown.
        ctx.data_mut(|d| d.insert_temp(done, true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(-4000.0, 0.0)));
        // FLICK_SIZE=WxH tests other window sizes (e.g. the narrow layout).
        let size = std::env::var("FLICK_SIZE").ok().and_then(|v| {
            let (w, h) = v.split_once('x')?;
            Some(egui::vec2(w.parse().ok()?, h.parse().ok()?))
        });
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size.unwrap_or(egui::vec2(1920.0, 1057.0))));
        return;
    }
    let (outer, monitor, maximized) = ctx.input(|i| (i.viewport().outer_rect, i.viewport().monitor_size, i.viewport().maximized));
    let (Some(outer), Some(monitor)) = (outer, monitor) else { return };
    ctx.data_mut(|d| d.insert_temp(done, true));
    // A saved size below the minimum (closed while minimized saves a tiny one, which
    // eframe restores as-is) would open a window too small to see: start over centred.
    let min = egui::Vec2::from(crate::MIN_SIZE);
    if maximized != Some(true) && (outer.width() < min.x || outer.height() < min.y) {
        let area = egui::Rect::from_min_size(egui::Pos2::ZERO, monitor);
        let Some(size) = reset_size(area, min) else {
            // Even the minimum doesn't fit this monitor (a small one, zoomed in): grown, it
            // would reach onto the next one. Still tiny and on it, it's maximized there.
            log::info!("window {outer:?} is below the minimum size, which doesn't fit {area:?}; maximizing");
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            return;
        };
        log::info!("window {outer:?} is below the minimum size; resetting to {size:?} in {area:?}");
        // Moved first: grown where it was, it could reach onto the next monitor and take
        // that one's scale before the move (in points) is converted.
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(centered_in(area, size)));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
        return;
    }
    if maximized != Some(true) && too_big(outer.size(), monitor) {
        log::info!("window {outer:?} exceeds monitor {monitor:?}; maximizing");
        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
    }
}

/// Whether a window of `size` can't fit on a monitor of `monitor` size. Sizes only: the
/// window's position is on the whole desktop, so a window on a monitor other than the
/// one at its origin (0, 0) isn't off-screen. (eframe pulls a saved one back onto a
/// monitor on Windows and drops an off-screen one on a Mac; on X11 that's the window manager's.)
fn too_big(size: egui::Vec2, monitor: egui::Vec2) -> bool {
    // A little slack for the invisible resize borders Windows adds around the frame.
    size.x > monitor.x + 24.0 || size.y > monitor.y + 24.0
}

/// The size a too-small window starts over at on a monitor's work `area`, or `None` when
/// even the `min`imum doesn't fit there.
fn reset_size(area: egui::Rect, min: egui::Vec2) -> Option<egui::Vec2> {
    let size = egui::Vec2::from(crate::DEFAULT_SIZE).min(area.size() * 0.9).max(min);
    (size.x <= area.width() && size.y <= area.height()).then_some(size)
}

/// The corner of a window of `size` in the middle of `area` (a monitor's, placed on the
/// whole desktop), kept inside it from the top left.
fn centered_in(area: egui::Rect, size: egui::Vec2) -> egui::Pos2 {
    (area.center() - size / 2.0).max(area.min)
}

/// The art the background fades out from, as the covers in it: one, or after skips in the
/// middle of fades, a mix of several, each with its share and brightness. The background
/// hands its pictures over the same way ([`crate::shader::Background::set_art`]).
#[derive(Clone, Debug, Default)]
struct FadingArt {
    parts: Vec<(f32, f32)>,
}

impl FadingArt {
    /// Covers mixed in at most: beyond, the two with the least share (long faded,
    /// nearly) become one.
    const MAX_PARTS: usize = 6;

    /// New art comes in with the fade from this to `cur` (its brightness) at `blend`: what
    /// fades out now is what shows, their mix.
    fn hand_over(&mut self, cur: f32, blend: f32) {
        let t = blend.clamp(0.0, 1.0);
        for part in &mut self.parts {
            part.0 *= 1.0 - t;
        }
        self.parts.push((t, cur));
        self.parts.retain(|&(share, _)| share > 1e-4);
        while self.parts.len() > Self::MAX_PARTS {
            self.parts.sort_by(|a, b| b.0.total_cmp(&a.0));
            let (a, b) = (self.parts.pop().unwrap_or_default(), self.parts.pop().unwrap_or_default());
            let share = a.0 + b.0;
            self.parts.push((share, (a.0 * a.1 + b.0 * b.1) / share));
        }
    }

    /// How dark to draw it when a cover of brightness `b` is drawn at `dim_for(b)`: each
    /// cover's own dimming, in its share. The background mixes the pictures in the light
    /// each gave (see `Shown::hand_over` in the shader), so drawn at this every spot shows
    /// as it did. A single brightness for the mix would dim it for their average, and a
    /// bright cover going dark, skipped halfway, would brighten at once.
    fn dim(&self, dim_for: impl Fn(f32) -> f32) -> f32 {
        let share: f32 = self.parts.iter().map(|&(s, _)| s).sum();
        if share > 1e-4 { self.parts.iter().map(|&(s, b)| s * dim_for(b)).sum::<f32>() / share } else { dim_for(0.0) }
    }
}

#[cfg(test)]
mod art_handover_tests {
    use super::FadingArt;

    /// A readable-style dimming: a bright cover dimmed much more than a dark one.
    fn dim_for(b: f32) -> f32 {
        crate::art::readable_dim(b)
    }

    /// A finished fade hands over the current art; a fade not yet begun, the previous one.
    #[test]
    fn hands_over_what_shows() {
        let mut f = FadingArt::default();
        f.hand_over(0.9, 1.0);
        assert!((f.dim(dim_for) - dim_for(0.9)).abs() < 1e-6);
        f.hand_over(0.1, 0.0);
        assert!((f.dim(dim_for) - dim_for(0.9)).abs() < 1e-6);
    }

    /// Bright going dark, skipped halfway: the mix fading out next is dimmed as the two
    /// were, each in its share; one averaged brightness would dim it over a tenth off.
    #[test]
    fn skip_mid_fade_keeps_each_dim() {
        let (bright, dark, t) = (0.9, 0.1, 0.5);
        let mut f = FadingArt::default();
        f.hand_over(bright, 1.0);
        let on_screen = (1.0 - t) * f.dim(dim_for) + t * dim_for(dark);
        f.hand_over(dark, t);
        assert!((f.dim(dim_for) - on_screen).abs() < 1e-6);
        let averaged = dim_for((1.0 - t) * bright + t * dark);
        assert!((averaged - on_screen).abs() > 0.1 * on_screen, "{averaged} vs {on_screen}");
    }

    /// Skips in quick succession: each hand-over keeps the dimming of the one before (to
    /// within a hair once the faintest covers have to be merged), and the mix stays small.
    #[test]
    fn rapid_skips_stay_continuous() {
        let mut f = FadingArt::default();
        f.hand_over(0.9, 1.0);
        for (i, cur) in [0.1, 0.8, 0.05, 0.7, 0.3, 0.95].into_iter().enumerate() {
            let t = 0.2 + 0.1 * i as f32;
            let on_screen = (1.0 - t) * f.dim(dim_for) + t * dim_for(cur);
            f.hand_over(cur, t);
            let tolerance = if i + 2 > FadingArt::MAX_PARTS { 0.01 * on_screen } else { 1e-5 };
            assert!((f.dim(dim_for) - on_screen).abs() < tolerance, "skip {i}");
            assert!(f.parts.len() <= FadingArt::MAX_PARTS);
            let share: f32 = f.parts.iter().map(|&(s, _)| s).sum();
            assert!((share - 1.0).abs() < 1e-4);
        }
    }
}

pub fn fmt_time(secs: u32) -> String {
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, (secs % 3600) / 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}

/// The time still to go ("-0:51"), with `left` and a length to count down from. Whole
/// seconds of both, so the time so far and the time left add up to the length; never
/// past it.
fn fmt_left(pos: f32, total: f32, left: bool) -> Option<String> {
    // At the end it's none, though the length was rounded up past it.
    (left && total > 0.0).then(|| format!("-{}", fmt_time(if pos >= total { 0 } else { whole_length(total).saturating_sub(pos as u32) })))
}

/// A stream's length in whole seconds, rounded as the song's listed length is: cut short,
/// 369.6 s read 6:09 beside the 6:10 in its row.
fn whole_length(total: f32) -> u32 {
    total.round() as u32
}

/// A running time as one label: "0:36 / 1:27", or with `left` the time still to go of
/// the length ("-0:51 / 1:27"), so one side runs and the other stays put either way.
pub fn fmt_running(pos: f32, total: f32, left: bool) -> String {
    format!("{} / {}", fmt_left(pos, total, left).unwrap_or_else(|| fmt_time(pos as u32)), fmt_time(whole_length(total)))
}

/// `msg` without the request URLs reqwest's errors name ("… for url (https://…)"), which
/// tell a listener nothing and run a toast across the window (#361), and name the song a
/// lyrics search was for, which the log leaves out too (`main.rs`).
pub fn without_urls(mut msg: String) -> String {
    const AT: &str = " for url (";
    while let Some(start) = msg.find(AT) {
        // Up to the bracket that closes it.
        let open = start + AT.len() - 1;
        let mut depth = 0;
        let end = msg[open..].char_indices().find_map(|(i, c)| {
            depth += match c {
                '(' => 1,
                ')' => -1,
                _ => 0,
            };
            (depth == 0).then_some(open + i + 1)
        });
        let Some(end) = end else { break };
        msg.replace_range(start..end, "");
    }
    msg
}

#[cfg(test)]
mod time_tests {
    use super::{fmt_running, fmt_time, saved_theme};

    #[test]
    fn the_saved_theme_goes_by_the_id_it_has_now() {
        let saved = |theme: &'static str| move |k: &str| (k == "theme").then(|| theme.to_owned());
        assert_eq!(saved_theme(None, &|_| None), "damru");
        assert_eq!(saved_theme(None, &saved("ytm-rs")), "damru");
        assert_eq!(saved_theme(None, &saved("lucid")), "lucid");
        assert_eq!(saved_theme(Some("ytm-rs".into()), &saved("lucid")), "damru");
        assert_eq!(saved_theme(None, &|k| (k == "default_theme").then(|| "1".to_owned())), "classic");
    }

    #[test]
    fn hours_are_shown_from_sixty_minutes_up() {
        assert_eq!(fmt_time(0), "0:00");
        assert_eq!(fmt_time(3599), "59:59");
        assert_eq!(fmt_time(3600), "1:00:00");
        assert_eq!(fmt_time(3725), "1:02:05");
        assert_eq!(fmt_time(5160), "1:26:00");
        assert_eq!(fmt_time(36_000), "10:00:00");
        assert_eq!(fmt_running(3665.0, 5160.0, false), "1:01:05 / 1:26:00");
        assert_eq!(fmt_running(3665.0, 5160.0, true), "-24:55 / 1:26:00");
    }

    #[test]
    fn the_time_left_adds_up_to_the_length() {
        // 87.9 s is 1:28: 0:36 gone, 0:52 to go.
        assert_eq!(fmt_running(36.7, 87.9, false), "0:36 / 1:28");
        assert_eq!(fmt_running(36.7, 87.9, true), "-0:52 / 1:28");
        // At the very end, and a position a hair past it.
        assert_eq!(fmt_running(87.9, 87.9, true), "-0:00 / 1:28");
        assert_eq!(fmt_running(90.0, 87.9, true), "-0:00 / 1:28");
    }

    #[test]
    fn one_label_counts_down_its_left_side() {
        assert_eq!(fmt_running(193.4, 236.2, false), "3:13 / 3:56");
        assert_eq!(fmt_running(193.4, 236.2, true), "-0:43 / 3:56");
        assert_eq!(fmt_running(240.0, 236.2, true), "-0:00 / 3:56");
        // No length: the time so far, as before.
        assert_eq!(fmt_running(12.0, 0.0, true), "0:12 / 0:00");
    }
}

#[cfg(test)]
mod focus_mini_tests {
    use super::{FocusChange, WindowAvailability, auto_mini_allowed, focus_mini_request};

    const SHOWN: WindowAvailability = WindowAvailability { busy: false, hidden: false, fullscreen: false };
    const MINI: WindowAvailability = WindowAvailability { busy: true, hidden: false, fullscreen: false };

    /// The focus state, a frame at a time.
    #[derive(Default)]
    struct Focus {
        active: bool,
        interacted: bool,
        restore_at: Option<f64>,
        switch_at: Option<f64>,
    }

    impl Focus {
        fn frame(&mut self, enabled: bool, window: WindowAvailability, lost: bool, regained: bool, now: f64) -> Option<bool> {
            self.frame_over(enabled, window, lost, regained, false, now)
        }

        fn frame_over(
            &mut self,
            enabled: bool,
            window: WindowAvailability,
            lost: bool,
            regained: bool,
            pointer_over: bool,
            now: f64,
        ) -> Option<bool> {
            focus_mini_request(
                enabled,
                &mut self.active,
                &mut self.interacted,
                &mut self.restore_at,
                &mut self.switch_at,
                window,
                FocusChange { lost, regained, pointer_over, now },
            )
        }
    }

    #[test]
    fn switches_only_when_enabled_and_restores_on_activation() {
        let mut f = Focus::default();
        assert_eq!(f.frame(true, SHOWN, true, false, 0.0), None);
        assert_eq!(f.frame(true, SHOWN, false, false, 0.05), None);
        assert_eq!(f.frame(true, SHOWN, false, false, 0.1), Some(true));
        assert!(f.active);
        assert_eq!(f.frame(true, MINI, false, true, 1.0), None);
        assert_eq!(f.frame(true, MINI, false, false, 1.05), Some(false));
        assert!(!f.active);
    }

    #[test]
    fn restoring_a_minimized_window_does_not_flash_the_mini_player() {
        // No frames run while minimized: the first one after restoring still sees the focus
        // lost back then, and the next one sees it come back.
        let mut f = Focus::default();
        assert_eq!(f.frame(true, SHOWN, true, false, 10.0), None);
        assert_eq!(f.frame(true, SHOWN, false, true, 10.02), None);
        assert_eq!(f.frame(true, SHOWN, false, false, 10.5), None);
        assert!(!f.active);
    }

    #[test]
    fn a_switch_that_waited_behind_a_minimized_window_waits_again() {
        let mut f = Focus::default();
        assert_eq!(f.frame(true, SHOWN, true, false, 0.0), None);
        // Minimized right after; the next frame comes on restoring, with focus coming back.
        assert_eq!(f.frame(true, SHOWN, false, false, 5.0), None);
        assert_eq!(f.frame(true, SHOWN, false, true, 5.02), None);
        assert!(!f.active);
        // Restored without focus: it still switches, a moment later.
        let mut f = Focus::default();
        assert_eq!(f.frame(true, SHOWN, true, false, 0.0), None);
        assert_eq!(f.frame(true, SHOWN, false, false, 5.0), None);
        assert_eq!(f.frame(true, SHOWN, false, false, 5.1), Some(true));
    }

    #[test]
    fn minimizing_cancels_a_pending_switch() {
        let mut f = Focus::default();
        assert_eq!(f.frame(true, SHOWN, true, false, 0.0), None);
        let hidden = WindowAvailability { busy: false, hidden: true, fullscreen: false };
        assert_eq!(f.frame(true, hidden, false, false, 0.05), None);
        assert_eq!(f.frame(true, SHOWN, false, false, 0.2), None);
        assert!(!f.active);
    }

    #[test]
    fn clicking_the_mini_player_keeps_it_open() {
        let mut f = Focus { active: true, ..Focus::default() };
        assert_eq!(f.frame(true, MINI, false, true, 1.0), None);
        f.interacted = true;
        assert_eq!(f.frame(true, MINI, false, false, 1.05), None);
        assert!(f.active);
        assert!(!f.interacted);
    }

    #[test]
    fn a_focus_that_follows_the_pointer_keeps_it_mini() {
        let mut f = Focus { active: true, ..Focus::default() };
        assert_eq!(f.frame_over(true, MINI, false, true, true, 1.0), None);
        assert_eq!(f.frame_over(true, MINI, false, false, true, 1.05), None);
        assert!(f.active);
        let mut f = Focus { active: true, ..Focus::default() };
        assert_eq!(f.frame_over(true, MINI, false, true, false, 1.0), None);
        assert_eq!(f.frame_over(true, MINI, false, false, false, 1.05), Some(false));
        assert!(!f.active);
    }

    #[test]
    fn a_pointer_that_arrives_after_the_focus_still_keeps_it_mini() {
        let mut f = Focus { active: true, ..Focus::default() };
        assert_eq!(f.frame_over(true, MINI, false, true, false, 1.0), None);
        assert_eq!(f.frame_over(true, MINI, false, false, true, 1.05), None);
        assert_eq!(f.frame_over(true, MINI, false, false, true, 1.1), None);
        assert!(f.active);
    }

    #[test]
    fn tray_interaction_suppresses_auto_mini() {
        assert!(!auto_mini_allowed(true, true, false));
        assert!(auto_mini_allowed(true, false, false));
    }

    #[test]
    fn an_open_file_picker_suppresses_auto_mini() {
        assert!(!auto_mini_allowed(true, false, true));
        let open = || super::PICKERS_OPEN.load(std::sync::atomic::Ordering::Relaxed) > 0;
        assert!(super::picking(open));
        assert!(!open());
    }

    #[test]
    fn unavailable_full_windows_do_not_switch() {
        for (busy, hidden, fullscreen) in [(true, false, false), (false, true, false), (false, false, true)] {
            let window = WindowAvailability { busy, hidden, fullscreen };
            let mut f = Focus::default();
            assert_eq!(f.frame(true, window, true, false, 0.0), None);
            assert_eq!(f.frame(true, window, false, false, 0.1), None);
            assert!(!f.active);
        }
        let mut f = Focus::default();
        assert_eq!(f.frame(false, SHOWN, true, false, 0.0), None);
        assert_eq!(f.frame(false, SHOWN, false, false, 0.1), None);
    }
}

#[cfg(test)]
mod spot_tests {
    use super::*;

    #[test]
    fn a_page_and_the_video_over_it_are_two_places() {
        let video = |id: &str| Some(Video { id: id.into(), ..Default::default() });
        let at = |video| Spot { page: Page::Home, video };
        assert!(at(None).same(&at(None)) && at(video("a")).same(&at(video("a"))));
        assert!(!at(None).same(&at(video("a"))) && !at(video("a")).same(&at(video("b"))));
    }
}

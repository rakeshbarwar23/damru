//! Windows' own player (Windows.Media.Playback), which decodes on the video hardware and reads
//! YouTube's stream. It hands over each picture, scaled to the size it's shown in, and the
//! interface draws it as a texture (`paint`), so the controls go over it as on a Mac.

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use egui::{Color32, Rect, pos2, vec2};
use raw_window_handle::HasWindowHandle;
use windows::Foundation::{TimeSpan, TypedEventHandler, Uri};
use windows::Graphics::DirectX::Direct3D11::IDirect3DSurface;
use windows::Media::Core::MediaSource;
use windows::Media::Playback::{MediaPlaybackItem, MediaPlaybackState, MediaPlayer};
use windows::Media::Streaming::Adaptive::{AdaptiveMediaSource, AdaptiveMediaSourceCreationStatus};
use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};
use windows::Web::Http::HttpClient;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGISurface;
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11SurfaceFromDXGISurface;
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::{HSTRING, Interface};

use super::Place;

pub const BLIND: bool = false;

/// How many players may wait beside the one that plays: the interface draws only one's
/// pictures.
pub const SPARE: usize = 0;

/// Redraws the window when there's a new picture.
static CTX: OnceLock<egui::Context> = OnceLock::new();

pub fn set_context(ctx: &egui::Context) {
    let _ = CTX.set(ctx.clone());
}

fn redraw() {
    if let Some(c) = CTX.get() {
        c.request_repaint();
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What the player's own threads and the window's both use.
#[derive(Default)]
struct Shared {
    /// Let go of: nothing more is to be done for it.
    gone: AtomicBool,
    want: AtomicBool,
    opened: AtomicBool,
    ended: AtomicBool,
    live: AtomicBool,
    pictured: AtomicBool,
    fill: AtomicBool,
    error: Mutex<Option<String>>,
    source: Mutex<Option<(AdaptiveMediaSource, MediaPlaybackItem)>>,
    /// Lines and bits a second of each size.
    sizes: Mutex<Vec<(u32, u32)>>,
    most: Mutex<Option<u32>>,
    /// The size pictures are wanted in; `None` while none is on show.
    target: Mutex<Option<(u32, u32)>>,
    /// The newest one, until it's drawn.
    frame: Mutex<Option<egui::ColorImage>>,
    gpu: Mutex<Option<Gpu>>,
}

impl Shared {
    fn fail(&self, why: impl std::fmt::Display) {
        if !self.gone.load(Relaxed) {
            lock(&self.error).get_or_insert_with(|| why.to_string());
            redraw();
        }
    }

    /// Keeps the stream to the size asked for.
    fn limit(&self) {
        let source = lock(&self.source);
        let Some((source, _)) = &*source else { return };
        let most = *lock(&self.most);
        let top = most.and_then(|m| {
            let sizes = lock(&self.sizes);
            sizes.iter().filter(|s| s.0 <= m).map(|s| s.1).max().or_else(|| sizes.iter().map(|s| s.1).min())
        });
        let value = top.and_then(|t| windows::Foundation::PropertyValue::CreateUInt32(t).ok()).and_then(|v| v.cast::<windows::Foundation::IReference<u32>>().ok());
        if let Err(e) = source.SetDesiredMaxBitrate(value.as_ref()) {
            log::warn!("player: couldn't limit the quality: {e}");
        }
    }

    /// The player has a new picture.
    fn copy(&self, player: &MediaPlayer) -> windows::core::Result<()> {
        if self.gone.load(Relaxed) {
            return Ok(());
        }
        let Some((w, h)) = *lock(&self.target) else { return Ok(()) };
        // One is being copied still: this one is left out.
        let Ok(mut gpu) = self.gpu.try_lock() else { return Ok(()) };
        if gpu.as_ref().is_none_or(|g| g.size != (w, h)) {
            let device = gpu.take().map(|g| (g.device, g.context));
            *gpu = Some(Gpu::new(device, w, h)?);
        }
        let Some(g) = &*gpu else { return Ok(()) };
        player.CopyFrameToVideoSurface(&g.surface)?;
        let image = g.read()?;
        *lock(&self.frame) = Some(image);
        self.pictured.store(true, Relaxed);
        redraw();
        Ok(())
    }
}

/// Where the player puts a picture, and the copy of it that can be read.
struct Gpu {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    texture: ID3D11Texture2D,
    readable: ID3D11Texture2D,
    surface: IDirect3DSurface,
    size: (u32, u32),
}

// SAFETY: the device is protected for use by several threads (`Gpu::device`), and one at a time
// has this, behind a lock.
unsafe impl Send for Gpu {}

impl Gpu {
    fn new(device: Option<(ID3D11Device, ID3D11DeviceContext)>, w: u32, h: u32) -> windows::core::Result<Self> {
        let (device, context) = match device {
            Some(d) => d,
            None => Self::device()?,
        };
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let staging = D3D11_TEXTURE2D_DESC { Usage: D3D11_USAGE_STAGING, BindFlags: 0, CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32, ..desc };
        let (mut texture, mut readable) = (None, None);
        // SAFETY: valid descriptions, and places for the answers.
        unsafe {
            device.CreateTexture2D(&desc, None, Some(&mut texture))?;
            device.CreateTexture2D(&staging, None, Some(&mut readable))?;
        }
        let (Some(texture), Some(readable)) = (texture, readable) else { return Err(windows::Win32::Foundation::E_FAIL.into()) };
        let surface = unsafe { CreateDirect3D11SurfaceFromDXGISurface(&texture.cast::<IDXGISurface>()?)? }.cast()?;
        Ok(Self { device, context, texture, readable, surface, size: (w, h) })
    }

    fn device() -> windows::core::Result<(ID3D11Device, ID3D11DeviceContext)> {
        let mut last = windows::core::Error::from(windows::Win32::Foundation::E_FAIL);
        for kind in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
            let (mut device, mut context) = (None, None);
            // SAFETY: places for the answers, the rest are plain values.
            match unsafe { D3D11CreateDevice(None, kind, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context)) } {
                Ok(()) => {
                    if let (Some(d), Some(c)) = (device, context) {
                        // The player draws from threads of its own.
                        if let Ok(m) = d.cast::<ID3D11Multithread>() {
                            let _ = unsafe { m.SetMultithreadProtected(true) };
                        }
                        return Ok((d, c));
                    }
                }
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn read(&self) -> windows::core::Result<egui::ColorImage> {
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        let mut pixels = Vec::with_capacity(w * h);
        // SAFETY: the mapped rows are `RowPitch` apart and at least `w` pixels long, until unmapped.
        unsafe {
            self.context.CopyResource(&self.readable, &self.texture);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(&self.readable, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            for y in 0..h {
                let row = std::slice::from_raw_parts(map.pData.cast::<u8>().add(y * map.RowPitch as usize), w * 4);
                pixels.extend(row.chunks_exact(4).map(|p| Color32::from_rgb(p[2], p[1], p[0])));
            }
            self.context.Unmap(&self.readable, 0);
        }
        Ok(egui::ColorImage::new([w, h], pixels))
    }
}

/// The player that's drawn, and its picture on the interface's side.
#[derive(Default)]
struct Screen {
    now: Option<(Arc<Shared>, MediaPlayer)>,
    texture: Option<egui::TextureHandle>,
}

thread_local! {
    static SCREEN: RefCell<Screen> = RefCell::default();
}

/// Where in `place` a picture `shape` wide for its height goes, and what part of it shows.
fn fit(place: Rect, shape: f32, fill: bool) -> (Rect, Rect) {
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    let own = place.width() / place.height().max(1.0);
    if fill {
        let part = if shape > own { vec2(own / shape, 1.0) } else { vec2(1.0, shape / own) };
        return (place, Rect::from_center_size(whole.center(), part));
    }
    // Less than a pixel or so off is filled, not edged in black.
    if (shape / own - 1.0).abs() < 0.005 {
        return (place, whole);
    }
    let size = if shape > own { vec2(place.width(), place.width() / shape) } else { vec2(place.height() * shape, place.height()) };
    (Rect::from_center_size(place.center(), size), whole)
}

/// Draws the video in `rect`.
pub fn paint(painter: &egui::Painter, rect: Rect, radius: f32) {
    SCREEN.with_borrow_mut(|screen| {
        painter.rect_filled(rect, radius, Color32::BLACK);
        let Some((shared, player)) = &screen.now else { return };
        let Some((w, h)) = natural(player) else { return };
        let (place, part) = fit(rect, w as f32 / h as f32, shared.fill.load(Relaxed));
        // As many pixels as show, and no more than the video has.
        let k = painter.ctx().pixels_per_point();
        let wide = ((place.width() / part.width() * k).round() as u32).clamp(16, w.max(16)) & !1;
        let high = ((f64::from(wide) * f64::from(h) / f64::from(w)).round() as u32).max(16) & !1;
        *lock(&shared.target) = Some((wide, high));
        if let Some(image) = lock(&shared.frame).take() {
            match &mut screen.texture {
                Some(t) => t.set(image, egui::TextureOptions::LINEAR),
                None => screen.texture = Some(painter.ctx().load_texture("video", image, egui::TextureOptions::LINEAR)),
            }
        }
        if let Some(t) = &screen.texture {
            let radius = if place == rect { radius } else { 0.0 };
            painter.add(egui::epaint::RectShape::filled(place, radius, Color32::WHITE).with_texture(t.id(), part));
        }
    });
}

/// The video's own size.
fn natural(player: &MediaPlayer) -> Option<(u32, u32)> {
    let s = player.PlaybackSession().ok()?;
    Some((s.NaturalVideoWidth().ok()?, s.NaturalVideoHeight().ok()?)).filter(|(w, h)| *w > 0 && *h > 0)
}

pub struct Engine {
    player: MediaPlayer,
    shared: Arc<Shared>,
    speed: Cell<f32>,
}

fn secs(t: TimeSpan) -> f64 {
    t.Duration as f64 / 1e7
}

/// Fetches the stream's list, leaves out what Windows doesn't play, and gives it to the player.
fn open(player: &MediaPlayer, shared: &Shared, url: &str, ua: &str) -> Result<(), String> {
    let said = |e: windows::core::Error| format!("{} ({:#010x})", e.message(), e.code().0);
    let source = (|| {
        let http = HttpClient::new()?;
        http.DefaultRequestHeaders()?.TryAppendWithoutValidation(&"User-Agent".into(), &ua.into())?;
        let uri = Uri::CreateUri(&url.into())?;
        let list = http.GetStringAsync(&uri)?.join()?.to_string();
        let (list, sizes) = crate::yt::plain(&list);
        *lock(&shared.sizes) = sizes;
        let stream = InMemoryRandomAccessStream::new()?;
        let writer = DataWriter::CreateDataWriter(&stream)?;
        writer.WriteBytes(list.as_bytes())?;
        writer.StoreAsync()?.join()?;
        writer.DetachStream()?;
        AdaptiveMediaSource::CreateFromStreamWithDownloaderAsync(&stream.GetInputStreamAt(0)?, &uri, &HSTRING::from("application/vnd.apple.mpegurl"), &http)?.join()
    })()
    .map_err(said)?;
    let status = source.Status().map_err(said)?;
    if status != AdaptiveMediaSourceCreationStatus::Success {
        let code = source.ExtendedError().map_or(0, |e| e.0);
        return Err(format!("Windows doesn't take the stream (status {}, {code:#010x})", status.0));
    }
    (|| {
        let source = source.MediaSource()?;
        shared.live.store(source.IsLive()?, Relaxed);
        let item = MediaPlaybackItem::Create(&MediaSource::CreateFromAdaptiveMediaSource(&source)?)?;
        *lock(&shared.source) = Some((source, item.clone()));
        shared.limit();
        if !shared.gone.load(Relaxed) {
            player.SetSource(&item)?;
        }
        Ok(())
    })()
    .map_err(said)
}

impl Engine {
    pub fn new(_window: &impl HasWindowHandle, url: &str, list: Option<&str>, ua: &str, _listed: Option<Duration>) -> Result<Self, String> {
        let shared = Arc::new(Shared::default());
        // The first picture says that there is one; `paint` then says how large.
        *lock(&shared.target) = Some((640, 360));
        let player = (|| {
            let player = MediaPlayer::new()?;
            player.SetAutoPlay(false)?;
            // The app tells Windows itself what plays (media.rs).
            player.CommandManager()?.SetIsEnabled(false)?;
            player.SetIsVideoFrameServerEnabled(true)?;
            let s = shared.clone();
            player.VideoFrameAvailable(&TypedEventHandler::new(move |p: windows::core::Ref<'_, MediaPlayer>, _| {
                if let Some(p) = p.as_ref()
                    && let Err(e) = s.copy(p)
                {
                    log::warn!("player: a picture couldn't be copied: {e}");
                    *lock(&s.gpu) = None;
                }
                Ok(())
            }))?;
            let s = shared.clone();
            player.MediaOpened(&TypedEventHandler::new(move |p: windows::core::Ref<'_, MediaPlayer>, _| {
                s.opened.store(true, Relaxed);
                if s.want.load(Relaxed)
                    && let Some(p) = p.as_ref()
                {
                    p.Play()?;
                }
                redraw();
                Ok(())
            }))?;
            let s = shared.clone();
            player.MediaEnded(&TypedEventHandler::new(move |_, _| {
                s.ended.store(true, Relaxed);
                s.want.store(false, Relaxed);
                redraw();
                Ok(())
            }))?;
            let s = shared.clone();
            player.MediaFailed(&TypedEventHandler::new(move |_, e: windows::core::Ref<'_, windows::Media::Playback::MediaPlayerFailedEventArgs>| {
                if let Some(e) = e.as_ref() {
                    let code = e.ExtendedErrorCode().map_or(0, |c| c.0);
                    s.fail(format!("{} ({}, {code:#010x})", e.ErrorMessage().unwrap_or_default(), e.Error().map_or(0, |e| e.0)));
                }
                Ok(())
            }))?;
            Ok(player)
        })()
        .map_err(|e: windows::core::Error| format!("Windows' media player isn't there: {e}. On an N edition of Windows, install the Media Feature Pack."))?;
        if list.is_some() {
            // Its reader of such streams has no VP9: the caller goes back to 1080p.
            shared.fail("no VP9 in streams on Windows");
        } else {
            let (p, s, url, ua) = (player.clone(), shared.clone(), url.to_owned(), ua.to_owned());
            std::thread::Builder::new()
                .name("video".into())
                .spawn(move || {
                    // SAFETY: a new thread, which ends without anything of its own left.
                    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
                    if let Err(e) = open(&p, &s, &url, &ua) {
                        s.fail(e);
                    }
                })
                .map_err(|e| e.to_string())?;
        }
        SCREEN.with_borrow_mut(|s| s.now = Some((shared.clone(), player.clone())));
        Ok(Self { player, shared, speed: Cell::new(1.0) })
    }

    fn state(&self) -> MediaPlaybackState {
        self.player.PlaybackSession().and_then(|s| s.PlaybackState()).unwrap_or(MediaPlaybackState::None)
    }

    pub fn ready(&self) -> bool {
        self.shared.opened.load(Relaxed)
    }

    /// Playing, or it would if it had the data.
    pub fn wanted(&self) -> bool {
        self.shared.want.load(Relaxed)
    }

    pub fn waiting(&self) -> bool {
        self.wanted() && self.state() != MediaPlaybackState::Playing
    }

    pub fn play(&self) {
        self.shared.want.store(true, Relaxed);
        self.shared.ended.store(false, Relaxed);
        // Before it's opened, `MediaOpened` does it.
        if self.ready() {
            let _ = self.player.Play();
        }
    }

    pub fn brief(&self, _on: bool) {}

    pub fn hurry(&self, _secs: f64) -> bool {
        false
    }

    pub fn pause(&self) {
        self.shared.want.store(false, Relaxed);
        if self.ready() {
            let _ = self.player.Pause();
        }
    }

    pub fn position(&self) -> f64 {
        if self.shared.ended.load(Relaxed)
            && let Some(d) = self.duration()
        {
            return d;
        }
        self.player.PlaybackSession().and_then(|s| s.Position()).map_or(0.0, secs)
    }

    /// `None` until it's known, and for a live stream.
    pub fn duration(&self) -> Option<f64> {
        if !self.ready() || self.shared.live.load(Relaxed) {
            return None;
        }
        self.player.PlaybackSession().and_then(|s| s.NaturalDuration()).ok().map(secs).filter(|d| *d > 0.0)
    }

    pub fn seek(&self, to: f64) {
        self.shared.ended.store(false, Relaxed);
        if let Ok(s) = self.player.PlaybackSession() {
            let _ = s.SetPosition(TimeSpan { Duration: (to.max(0.0) * 1e7) as i64 });
        }
    }

    pub fn set_speed(&self, speed: f32) {
        self.speed.set(speed);
        if let Ok(s) = self.player.PlaybackSession() {
            let _ = s.SetPlaybackRate(speed.into());
        }
    }

    /// How far it's loaded from where it plays, seconds.
    pub fn loaded_to(&self) -> f64 {
        let at = self.position();
        let Ok(ranges) = self.player.PlaybackSession().and_then(|s| s.GetBufferedRanges()) else { return 0.0 };
        ranges.into_iter().map(|r| (secs(r.Start), secs(r.End))).filter(|(start, end)| *start <= at + 1.0 && *end >= at).map(|(_, end)| end).fold(0.0, f64::max)
    }

    pub fn set_gain(&self, gain: f32) {
        let _ = self.player.SetVolume(gain.clamp(0.0, 1.0).into());
    }

    /// Out of sight, no pictures are copied. Where it is, `paint` is told.
    pub fn place(&self, place: Option<Place>) {
        let mut target = lock(&self.shared.target);
        match place {
            None => *target = None,
            Some([_, _, w, h]) => {
                target.get_or_insert(((w as u32).max(16) & !1, (h as u32).max(16) & !1));
            }
        }
    }

    pub fn set_fill(&self, on: bool) {
        self.shared.fill.store(on, Relaxed);
    }

    pub fn voices(&self) -> Vec<(String, bool)> {
        let source = lock(&self.shared.source);
        let Some(tracks) = source.as_ref().and_then(|(_, item)| item.AudioTracks().ok()) else { return Vec::new() };
        let on = tracks.SelectedIndex().unwrap_or(-1);
        let name = |t: windows::Media::Core::IMediaTrack| {
            let label = t.Label().map(|l| l.to_string()).unwrap_or_default();
            if label.is_empty() { t.Language().map(|l| l.to_string()).unwrap_or_default() } else { label }
        };
        (0..tracks.Size().unwrap_or(0)).filter_map(|i| Some((name(tracks.GetAt(i).ok()?.cast().ok()?), i as i32 == on))).collect()
    }

    pub fn pick_voice(&self, which: usize) {
        if let Some((_, item)) = &*lock(&self.shared.source)
            && let Ok(tracks) = item.AudioTracks()
        {
            let _ = tracks.SetSelectedIndex(which as i32);
        }
    }

    /// No larger a picture than this, of those the stream comes in.
    pub fn set_most(&self, most: Option<(u32, u32)>) {
        *lock(&self.shared.most) = most.map(|(w, h)| crate::yt::lines(w, h));
        self.shared.limit();
    }

    pub fn picture(&self) -> Option<(u32, u32)> {
        natural(&self.player).filter(|_| self.shared.pictured.load(Relaxed))
    }

    pub fn error(&self) -> Option<String> {
        lock(&self.shared.error).clone()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.shared.gone.store(true, Relaxed);
        SCREEN.with_borrow_mut(|s| {
            if s.now.as_ref().is_some_and(|(n, _)| Arc::ptr_eq(n, &self.shared)) {
                *s = Screen::default();
            }
        });
        let _ = self.player.Pause();
        let _ = self.player.Close();
        *lock(&self.shared.source) = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_fitted_or_fills() {
        let place = Rect::from_min_size(pos2(10.0, 10.0), vec2(400.0, 100.0));
        let (at, part) = fit(place, 2.0, false);
        assert_eq!((at.size(), part.size()), (vec2(200.0, 100.0), vec2(1.0, 1.0)));
        let (at, part) = fit(place, 2.0, true);
        assert_eq!((at, part.size()), (place, vec2(1.0, 0.5)));
    }
}

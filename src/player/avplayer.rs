//! AVPlayer in a view of its own, *under* the one the interface is drawn in, which is cut away
//! where the video shows (`shader::cut`): the controls, menus and the rest then go over the
//! picture. Should the cut not be possible, the view goes over the interface instead.

// Which AVFoundation calls are marked unsafe differs between versions of the bindings.
#![allow(unused_unsafe)]

use std::cell::Cell;
use std::time::Duration;

use dispatch2::{DispatchQueue, DispatchRetained};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{NSColor, NSView, NSWindowOrderingMode};
use objc2_av_foundation::{
    AVAssetResourceLoader, AVAssetResourceLoaderDelegate, AVAssetResourceLoadingRequest, AVAudioTimePitchAlgorithmTimeDomain, AVLayerVideoGravityResizeAspect, AVLayerVideoGravityResizeAspectFill, AVMediaCharacteristicAudible, AVMediaSelectionGroup, AVPlayer, AVPlayerItem, AVPlayerItemStatus, AVPlayerLayer, AVPlayerTimeControlStatus, AVURLAsset, AVURLAssetHTTPUserAgentKey, NSValueAVFoundationExtensions,
};
use objc2_core_media::CMTime;
use objc2_quartz_core::CATransaction;
use objc2_foundation::{NSData, NSDictionary, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSURL};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use super::Place;

/// On a Mac a video without a picture has something wrong with it.
pub const BLIND: bool = false;

/// How many players may wait beside the one that plays (`Player::get_ready`).
pub const SPARE: usize = 2;

/// How much of the video is loaded ahead, seconds; and of one that only may be played.
const BRIEF: f64 = 6.0;
const AHEAD: f64 = 60.0;
/// In 4K, a minute of which would be hundreds of megabytes.
const AHEAD_SHARP: f64 = 30.0;

/// An address that is no address: the player asks [`Giver`] for what's there.
const OWN: &str = "damru-list://video/master.m3u8";

#[link(name = "VideoToolbox", kind = "framework")]
unsafe extern "C" {
    fn VTRegisterSupplementalVideoDecoderIfAvailable(codec: u32);
    fn VTIsHardwareDecodeSupported(codec: u32) -> u8;
}

/// The Mac's VP9 decoder, which an app has to ask for once before it's let have it. Whether
/// there is one on its video hardware.
fn vp9() -> bool {
    static THERE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    const VP09: u32 = u32::from_be_bytes(*b"vp09");
    // SAFETY: both only take a number, from any thread.
    *THERE.get_or_init(|| unsafe {
        VTRegisterSupplementalVideoDecoderIfAvailable(VP09);
        VTIsHardwareDecodeSupported(VP09) != 0
    })
}

define_class!(
    /// Gives the player a list of sizes made here. What the list names it gets by itself.
    // SAFETY: NSObject asks nothing of its subclasses, and there's no Drop.
    #[unsafe(super(NSObject))]
    #[name = "DamruListGiver"]
    #[ivars = String]
    struct Giver;

    unsafe impl NSObjectProtocol for Giver {}

    unsafe impl AVAssetResourceLoaderDelegate for Giver {
        #[unsafe(method(resourceLoader:shouldWaitForLoadingOfRequestedResource:))]
        fn asked(&self, _loader: &AVAssetResourceLoader, request: &AVAssetResourceLoadingRequest) -> bool {
            // SAFETY: the request is the one being asked, on the loader's own queue.
            unsafe {
                if let Some(data) = request.dataRequest() {
                    let all = self.ivars().as_bytes();
                    let from = usize::try_from(data.requestedOffset()).unwrap_or(0).min(all.len());
                    data.respondWithData(&NSData::with_bytes(&all[from..]));
                }
                request.finishLoading();
            }
            true
        }
    }
);

impl Giver {
    fn new(list: &str) -> Retained<Self> {
        let this = Self::alloc().set_ivars(list.to_owned());
        // SAFETY: NSObject's own `init`.
        unsafe { msg_send![super(this), init] }
    }
}

pub struct Engine {
    player: Retained<AVPlayer>,
    view: Retained<NSView>,
    layer: Retained<AVPlayerLayer>,
    /// The view the interface is drawn in.
    drawn: Retained<NSView>,
    /// The video goes under it, not over it.
    under: bool,
    speed: Cell<f32>,
    /// The loader doesn't keep them.
    _giver: Option<(Retained<Giver>, DispatchRetained<DispatchQueue>)>,
}

/// The interface's view, of `window`.
fn drawn_view(window: &impl HasWindowHandle) -> Result<Retained<NSView>, String> {
    MainThreadMarker::new().ok_or("not on the main thread")?;
    let handle = window.window_handle().map_err(|e| e.to_string())?;
    let RawWindowHandle::AppKit(h) = handle.as_raw() else { return Err("not a Mac window".into()) };
    // SAFETY: the handle is the window's live NSView, and we are on the main thread.
    unsafe { Retained::retain(h.ns_view.cast::<NSView>().as_ptr()) }.ok_or_else(|| "no view".into())
}

/// Black behind the interface, where it's cut away and the video has nothing to show: the
/// window is made see-through for the cut, and the desktop would show there.
pub fn back_window(window: &impl HasWindowHandle) {
    if let Some(w) = drawn_view(window).ok().and_then(|v| v.window()) {
        w.setBackgroundColor(Some(&NSColor::blackColor()));
    }
}

impl Engine {
    /// Plays what's at `url`, or the sizes in `list` only, which are VP9.
    pub fn new(window: &impl HasWindowHandle, url: &str, list: Option<&str>, ua: &str, _listed: Option<Duration>) -> Result<Self, String> {
        let mtm = MainThreadMarker::new().ok_or("not on the main thread")?;
        let drawn = drawn_view(window)?;
        let under = crate::shader::can_cut();
        // Without the decoder it fails, and is let go of.
        if list.is_some() && !vp9() {
            log::warn!("player: no VP9 decoder on this Mac");
        }
        let url = if list.is_some() { OWN } else { url };
        // SAFETY: plain AVFoundation and AppKit calls on the main thread, with valid objects.
        unsafe {
            let url = NSURL::URLWithString(&NSString::from_str(url)).ok_or("bad stream address")?;
            let ua = NSString::from_str(ua);
            let value: &AnyObject = &ua;
            let options = NSDictionary::<NSString, AnyObject>::from_slices(&[AVURLAssetHTTPUserAgentKey], &[value]);
            let asset = AVURLAsset::URLAssetWithURL_options(&url, Some(&options));
            // On a queue of its own: the window's thread may be waiting for the player.
            let giver = list.map(|l| (Giver::new(l), DispatchQueue::new("damru.list", None)));
            if let Some((giver, queue)) = &giver {
                asset.resourceLoader().setDelegate_queue(Some(ProtocolObject::from_ref(&**giver)), Some(queue));
            }
            let item = AVPlayerItem::playerItemWithAsset(&asset, mtm);
            // Left to itself it can load minutes ahead, which in 4K is hundreds of megabytes.
            item.setPreferredForwardBufferDuration(if list.is_some() { AHEAD_SHARP } else { AHEAD });
            let player = AVPlayer::playerWithPlayerItem(Some(&item), mtm);
            let layer = AVPlayerLayer::playerLayerWithPlayer(Some(&player));
            if let Some(gravity) = AVLayerVideoGravityResizeAspect {
                layer.setVideoGravity(gravity);
            }
            let view = NSView::initWithFrame(NSView::alloc(mtm), NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(1.0, 1.0)));
            view.setLayer(Some(&layer));
            view.setWantsLayer(true);
            // Filling its place, the picture is larger than it.
            layer.setMasksToBounds(true);
            // Out of sight until it's given its place.
            view.setHidden(true);
            let engine = Self { player, view, layer, drawn, under, speed: Cell::new(1.0), _giver: giver };
            engine.attach();
            Ok(engine)
        }
    }

    /// Puts the video's view where it belongs, unless it's there.
    fn attach(&self) -> Option<Retained<NSView>> {
        // SAFETY: on the main thread, as the views' owner is.
        unsafe {
            let parent = if self.under { self.drawn.superview()? } else { self.drawn.clone() };
            if self.view.superview().as_ref() != Some(&parent) {
                if self.under {
                    parent.addSubview_positioned_relativeTo(&self.view, NSWindowOrderingMode::Below, Some(&self.drawn));
                } else {
                    parent.addSubview(&self.view);
                }
            }
            Some(parent)
        }
    }

    /// Ready to be moved to a position.
    pub fn ready(&self) -> bool {
        unsafe { self.player.currentItem().is_some_and(|i| i.status() == AVPlayerItemStatus::ReadyToPlay) }
    }

    /// Playing, or it would if it had the data.
    pub fn wanted(&self) -> bool {
        unsafe { self.player.timeControlStatus() != AVPlayerTimeControlStatus::Paused }
    }

    pub fn waiting(&self) -> bool {
        unsafe { self.player.timeControlStatus() == AVPlayerTimeControlStatus::WaitingToPlayAtSpecifiedRate }
    }

    pub fn play(&self) {
        // What `play` does, at another speed.
        unsafe { self.player.setRate(self.speed.get()) }
    }

    /// One that waits to be played loads only its start; `false`: it's played now.
    pub fn brief(&self, on: bool) {
        if let Some(item) = unsafe { self.player.currentItem() } {
            unsafe { item.setPreferredForwardBufferDuration(if on { BRIEF } else if self._giver.is_some() { AHEAD_SHARP } else { AHEAD }) };
        }
    }

    /// Starts with what's there, if that's `secs`, rather than wait until it's sure not to stop
    /// again. Whether it's playing now.
    pub fn hurry(&self, secs: f64) -> bool {
        if self.ready() && self.wanted() && !self.waiting() {
            return true;
        }
        let may = self.ready() && self.waiting() && self.loaded_to() - self.position() > secs;
        if may {
            unsafe { self.player.playImmediatelyAtRate(self.speed.get()) }
        }
        may
    }

    pub fn pause(&self) {
        unsafe { self.player.pause() }
    }

    pub fn position(&self) -> f64 {
        unsafe { self.player.currentTime().seconds() }
    }

    /// `None` until it's known, and for a live stream, whose length is indefinite.
    pub fn duration(&self) -> Option<f64> {
        unsafe { self.player.currentItem().map(|i| i.duration().seconds()).filter(|d| d.is_finite()) }
    }

    pub fn seek(&self, to: f64) {
        // Never before it: a part to skip would be run into again, and a chapter begins where it
        // begins. A little after will do, which is quicker found.
        let at = |s: f64| unsafe { CMTime::with_seconds(s, 600) };
        unsafe { self.player.seekToTime_toleranceBefore_toleranceAfter(at(to.max(0.0)), at(0.0), at(0.3)) }
    }

    pub fn set_speed(&self, speed: f32) {
        self.speed.set(speed);
        unsafe {
            // Voices keep their pitch.
            if let (Some(item), Some(way)) = (self.player.currentItem(), AVAudioTimePitchAlgorithmTimeDomain) {
                item.setAudioTimePitchAlgorithm(way);
            }
            if self.wanted() {
                self.player.setRate(speed);
            }
        }
    }

    /// How far it's loaded from where it plays, seconds.
    pub fn loaded_to(&self) -> f64 {
        let at = self.position();
        let Some(item) = (unsafe { self.player.currentItem() }) else { return 0.0 };
        let ranges = unsafe { item.loadedTimeRanges() };
        let ends = ranges.iter().map(|r| {
            let r = unsafe { r.CMTimeRangeValue() };
            let start = unsafe { r.start.seconds() };
            (start, start + unsafe { r.duration.seconds() })
        });
        ends.filter(|(start, end)| *start <= at + 1.0 && *end >= at).map(|(_, end)| end).fold(0.0, f64::max)
    }

    pub fn set_gain(&self, gain: f32) {
        unsafe { self.player.setVolume(gain) }
    }

    pub fn place(&self, place: Option<Place>) {
        self.view.setHidden(place.is_none());
        let Some([x, y, w, h]) = place else { return };
        let Some(parent) = self.attach() else { return };
        // `place` goes by the interface's view, from its top.
        let y = if self.drawn.isFlipped() { y } else { self.drawn.bounds().size.height - y - h };
        let rect = NSRect::new(NSPoint::new(x, y), NSSize::new(w, h));
        // At once: the layer would glide there by itself, behind the frame drawn around it.
        CATransaction::begin();
        CATransaction::setDisableActions(true);
        self.view.setFrame(if self.under { self.drawn.convertRect_toView(rect, Some(&parent)) } else { rect });
        CATransaction::commit();
    }

    /// All of its place filled, the picture's edges cut off; or all of the picture in it.
    pub fn set_fill(&self, on: bool) {
        let way = unsafe { if on { AVLayerVideoGravityResizeAspectFill } else { AVLayerVideoGravityResizeAspect } };
        if let Some(way) = way {
            unsafe { self.layer.setVideoGravity(way) };
        }
    }

    /// The languages of its sound, once it's ready.
    #[allow(deprecated)] // The new way answers later; it's read by then.
    fn sound(&self) -> Option<Retained<AVMediaSelectionGroup>> {
        unsafe { self.player.currentItem()?.asset().mediaSelectionGroupForMediaCharacteristic(AVMediaCharacteristicAudible?) }
    }

    pub fn voices(&self) -> Vec<(String, bool)> {
        let (Some(item), Some(group)) = (unsafe { self.player.currentItem() }, self.sound()) else { return Vec::new() };
        unsafe {
            let on = item.currentMediaSelection().selectedMediaOptionInMediaSelectionGroup(&group);
            group.options().iter().map(|o| (o.displayName().to_string(), on.as_ref() == Some(&o))).collect()
        }
    }

    pub fn pick_voice(&self, which: usize) {
        let (Some(item), Some(group)) = (unsafe { self.player.currentItem() }, self.sound()) else { return };
        if let Some(o) = unsafe { group.options() }.iter().nth(which) {
            unsafe { item.selectMediaOption_inMediaSelectionGroup(Some(&o), &group) };
        }
    }

    /// No larger a picture than this, of those the stream comes in.
    pub fn set_most(&self, most: Option<(u32, u32)>) {
        let (w, h) = most.unwrap_or((0, 0));
        if let Some(item) = unsafe { self.player.currentItem() } {
            // Zero is no limit.
            unsafe { item.setPreferredMaximumResolution(NSSize::new(w.into(), h.into())) };
        }
    }

    pub fn picture(&self) -> Option<(u32, u32)> {
        let size = unsafe { self.player.currentItem()?.presentationSize() };
        Some((size.width as u32, size.height as u32))
    }

    pub fn error(&self) -> Option<String> {
        unsafe {
            let item = self.player.currentItem().and_then(|i| i.error());
            let e = item.or_else(|| self.player.error())?;
            Some(format!("{} ({} {})", e.localizedDescription(), e.domain(), e.code()))
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        unsafe { self.player.pause() };
        self.view.removeFromSuperview();
    }
}

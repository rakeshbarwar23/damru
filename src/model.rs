//! App-side data types: a video, and its thumbnails.

/// A YouTube video.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Video {
    pub id: String,
    pub title: String,
    /// The channel's name, and its id for its page.
    pub channel: String,
    pub channel_id: Option<String>,
    /// Seconds; `None` for a live stream, or before YouTube has said.
    pub duration: Option<u32>,
    #[serde(default)]
    pub thumbs: Vec<Thumb>,
    /// On now, as it happens.
    #[serde(default)]
    pub live: bool,
    /// Views and age as YouTube puts them, "2M views · 3 weeks ago", where it was listed.
    #[serde(default)]
    pub info: String,
    /// One of the upright, short ones, which have a view of their own (`ui/shorts.rs`).
    #[serde(default)]
    pub short: bool,
    /// Not a video but a mix YouTube makes, by its id: this is the first in it.
    #[serde(default)]
    pub mix: Option<String>,
}

impl Video {
    /// The mix that starts from it: more like it, one after another.
    pub fn as_mix(&self) -> Self {
        Self { mix: Some(self.mix.clone().unwrap_or_else(|| format!("RD{}", self.id))), short: false, ..self.clone() }
    }

    /// Whether it's the same in a list, where a video and the mix from it can both be.
    pub fn same(&self, other: &Self) -> bool {
        self.id == other.id && self.mix == other.mix
    }

    /// The thumbnail for the background's colours.
    pub fn art_url(&self) -> Option<String> {
        pick(&self.thumbs, 320).map(str::to_owned)
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Thumb {
    pub url: String,
    pub width: u32,
    pub height: u32,
}

impl Thumb {
    /// UV rect of the centered 16:9 part of an image `width × height` pixels, from its own
    /// shape: a 4:3 video thumbnail loses its letterbox bars (the middle 75%), a 3:2 one
    /// its middle 84%, a square cover its top and bottom, a wider image its sides. Never
    /// stretched.
    pub fn wide_uv_for(width: u32, height: u32) -> egui::Rect {
        use egui::{pos2, Rect};
        const TARGET: f32 = 16.0 / 9.0;
        let ratio = if width > 0 && height > 0 { width as f32 / height as f32 } else { TARGET };
        if ratio > TARGET {
            let w = TARGET / ratio;
            Rect::from_min_max(pos2(0.5 - w / 2.0, 0.0), pos2(0.5 + w / 2.0, 1.0))
        } else {
            let h = ratio / TARGET;
            Rect::from_min_max(pos2(0.0, 0.5 - h / 2.0), pos2(1.0, 0.5 + h / 2.0))
        }
    }

}

/// Smallest thumbnail at least `min_px` wide (falls back to the largest).
pub fn pick_thumb(thumbs: &[Thumb], min_px: u32) -> Option<&Thumb> {
    let square_side = |t: &&Thumb| square_crop_px(t.width, t.height).map_or(t.width, |(_, _, side)| side);
    thumbs.iter().filter(|t| square_side(t) >= min_px).min_by_key(square_side).or_else(|| thumbs.iter().max_by_key(square_side))
}

/// The square region of a `w × h` image that [`Thumb::square_uv`] shows, as
/// `(x, y, side)` in pixels: `None` when the image already is that square (or close
/// enough that nothing shows). Image work that doesn't run through a texture's UV —
/// the backdrop's colours — crops with this first, so what it reads matches the
/// sleeve the sleeve crops in flight.
pub fn square_crop_px(w: u32, h: u32) -> Option<(u32, u32, u32)> {
    let ratio = if h > 0 { w as f32 / h as f32 } else { 1.0 };
    let side = if ratio > 1.6 {
        // A 16:9 picture: its middle square, the sides off.
        h
    } else if ratio > 1.2 {
        // 16:9 picture inside a 4:3 frame: content is the middle 75% vertically.
        (h as f32 * 0.75) as u32
    } else {
        return None;
    };
    Some(((w - side) / 2, (h - side) / 2, side.max(1)))
}

/// The URL of the thumbnail [`pick_thumb`] picks.
pub fn pick(thumbs: &[Thumb], min_px: u32) -> Option<&str> {
    pick_thumb(thumbs, min_px).map(|t| t.url.as_str())
}

/// A YouTube video thumbnail's largest size (1280×720), for one listed smaller. Not every
/// video has one that big: it fails to load, and the one listed stays.
pub fn ytimg_max(url: &str) -> Option<String> {
    let id = url.split_once("i.ytimg.com/vi/")?.1.split('/').next().filter(|id| !id.is_empty())?;
    Some(format!("https://i.ytimg.com/vi/{id}/maxresdefault.jpg"))
}

/// [`sized`], omitting `-p` square cropping when `wide` so landscape images on Google's
/// host keep their aspect ratio instead of being returned cropped square.
pub fn sized_for(url: &str, px: u32, wide: bool) -> String {
    if (url.contains("googleusercontent.com") || url.contains("ggpht.com"))
        && let Some(i) = url.rfind('=')
    {
        // A square one that asked to be cropped to fill (`-p`, `-c`; artist photos are
        // often portrait) keeps that unless a widescreen card wants the original frame.
        let crop = !wide && square_crop(&url[i + 1..]);
        return format!("{}=w{px}-h{px}{}-l90-rj", &url[..i], if crop { "-p" } else { "" });
    }
    url.to_owned()
}

/// Whether image options like `w120-h120-p-l90-rj` or `s120-c-k-no` ask for a square crop.
fn square_crop(opts: &str) -> bool {
    let parts: Vec<&str> = opts.split('-').collect();
    if !parts.iter().any(|p| *p == "p" || *p == "c") {
        return false;
    }
    let num = |prefix: char| parts.iter().find_map(|p| p.strip_prefix(prefix)?.parse::<u32>().ok());
    parts.iter().any(|p| p.strip_prefix('s').is_some_and(|n| n.parse::<u32>().is_ok())) || matches!((num('w'), num('h')), (Some(w), Some(h)) if w == h)
}


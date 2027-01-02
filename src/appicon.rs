//! Settings › Appearance › App icon: alternative icons for the window, the Dock and the menu
//! bar. On macOS the choice also goes on the `.app` bundle as its custom icon, which the
//! Dock shows once the app quits.
//!
//! The choice lives in `<data dir>/app_icon` as plain text, so `main` can read it
//! before the window opens.

use std::path::Path;

pub struct Variant {
    pub id: &'static str,
    /// Its name in the app's language; looked up when shown, once the language is picked.
    label: fn() -> &'static str,
    /// A 256 px PNG, drawn to its edges.
    pub png: &'static [u8],
    /// The same with a thicker cord and bigger beads, for sizes up to `SMALL`.
    small: Option<&'static [u8]>,
}

/// The glass icons, each with its small drawing.
macro_rules! variant {
    ($id:literal, $label:expr) => {
        Variant {
            id: $id,
            label: $label,
            png: include_bytes!(concat!("../assets/icon/", $id, ".png")),
            small: Some(include_bytes!(concat!("../assets/icon/", $id, "-small.png"))),
        }
    };
}

/// The first, flat icons (each one's SVG is beside it).
macro_rules! flat {
    ($id:literal, $label:expr) => {
        Variant { id: $id, label: $label, png: include_bytes!(concat!("../assets/icon/", $id, ".png")), small: None }
    };
}

/// The default, and the icon the bundle is built with.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub const CLASSIC: &str = "classic";

pub static ALL: &[Variant] = &[
    variant!("classic", || crate::tr!("settings-app-icon-classic")),
    variant!("graphite", || crate::tr!("app-icon-graphite")),
    variant!("ocean", || crate::tr!("app-icon-ocean")),
    variant!("violet", || crate::tr!("app-icon-violet")),
    variant!("paper", || crate::tr!("app-icon-paper")),
    flat!("flat-classic", || crate::tr!("app-icon-flat-classic")),
    flat!("flat-graphite", || crate::tr!("app-icon-flat-graphite")),
    flat!("flat-ocean", || crate::tr!("app-icon-flat-ocean")),
    flat!("flat-violet", || crate::tr!("app-icon-flat-violet")),
    flat!("flat-paper", || crate::tr!("app-icon-flat-paper")),
];

pub fn get(id: &str) -> &'static Variant {
    ALL.iter().find(|v| v.id == id).unwrap_or(&ALL[0])
}

impl Variant {
    pub fn name(&self) -> &'static str {
        (self.label)()
    }

    /// Pixels at `size` px.
    pub fn rgba(&self, size: u32) -> Option<image::RgbaImage> {
        let png = self.small.filter(|_| size <= SMALL).unwrap_or(self.png);
        let img = image::load_from_memory(png).ok()?.into_rgba8();
        Some(if img.width() == size { img } else { image::imageops::resize(&img, size, size, image::imageops::FilterType::Lanczos3) })
    }

    /// The window icon at its full size. On macOS the Dock fits the whole canvas into its tile,
    /// so the artwork is shrunk to match the icons around it.
    pub fn icon_data(&self) -> Option<egui::IconData> {
        let img = self.rgba(ICON_CANVAS)?;
        let img = if cfg!(target_os = "macos") { inset(&img, DOCK_BODY) } else { img };
        Some(egui::IconData { width: img.width(), height: img.height(), rgba: img.into_raw() })
    }
}

/// Up to this many pixels the cord of the full drawing fades away.
const SMALL: u32 = 48;
const ICON_CANVAS: u32 = 256;
/// Apple's icon grid puts the body at about 80% of the canvas (824 of 1024 px).
const DOCK_BODY: u32 = 208;

/// `img` shrunk to `body` px square and centered on a transparent canvas of its own size.
fn inset(img: &image::RgbaImage, body: u32) -> image::RgbaImage {
    let (w, h) = img.dimensions();
    let small = image::imageops::resize(img, body, body, image::imageops::FilterType::Lanczos3);
    let mut canvas = image::RgbaImage::new(w, h);
    image::imageops::replace(&mut canvas, &small, i64::from((w - body) / 2), i64::from((h - body) / 2));
    canvas
}

pub fn load(data_dir: &Path) -> &'static str {
    let id = std::fs::read_to_string(data_dir.join("app_icon")).unwrap_or_default();
    get(id.trim()).id
}

pub fn save(data_dir: &Path, id: &str) {
    if let Err(e) = std::fs::write(data_dir.join("app_icon"), id) {
        log::warn!("couldn't save the app icon choice: {e}");
    }
}

/// Put the chosen icon on the app's bundle, in the background.
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
pub fn sync_bundle(id: &'static str, data_dir: &Path) {
    #[cfg(target_os = "macos")]
    {
        let data_dir = data_dir.to_owned();
        std::thread::Builder::new()
            .name("app-icon".into())
            .spawn(move || {
                if let Err(e) = bundle::sync(get(id), &data_dir) {
                    log::warn!("app icon {id}: {e:#}");
                }
            })
            .ok();
    }
}

/// The bundle's custom icon (Classic takes it away). A new build puts a new bundle in place
/// without it, so this also runs at launch.
#[cfg(target_os = "macos")]
mod bundle {
    use std::path::Path;

    use super::Variant;

    /// Finder's file for a folder's custom icon; the bundle has it while one is set.
    const CUSTOM_ICON: &str = "Icon\r";
    /// In the data dir: the icon last put on the bundle, so a launch doesn't set it again.
    const MARK: &str = "bundle_icon";

    pub fn sync(v: &Variant, data_dir: &Path) -> anyhow::Result<()> {
        let exe = std::env::current_exe()?;
        // Not from a bundle: a development build.
        let Some(bundle) = crate::restart::bundle_of(&exe) else { return Ok(()) };
        let has_custom = bundle.join(CUSTOM_ICON).exists();
        let mark = data_dir.join(MARK);
        if v.id == super::CLASSIC {
            if has_custom {
                anyhow::ensure!(crate::dock_icon::set_bundle(None, bundle), "macOS kept the custom icon of {}", bundle.display());
                let _ = std::fs::remove_file(&mark);
            }
            return Ok(());
        }
        if has_custom && std::fs::read_to_string(&mark).is_ok_and(|m| m == v.id) {
            return Ok(());
        }
        let icon = v.icon_data().ok_or_else(|| anyhow::anyhow!("no pixels for icon {}", v.id))?;
        anyhow::ensure!(crate::dock_icon::set_bundle(Some(&icon), bundle), "macOS didn't set the icon of {}", bundle.display());
        std::fs::write(&mark, v.id)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_decodes_at_every_size() {
        for v in ALL {
            for size in [16, 32, 256] {
                let img = v.rgba(size).unwrap_or_else(|| panic!("{} doesn't decode at {size}", v.id));
                assert_eq!(img.dimensions(), (size, size), "{}", v.id);
            }
            assert!(v.icon_data().is_some());
        }
        assert_eq!(get("nonsense").id, CLASSIC);
    }

    #[test]
    fn the_glass_icon_is_the_default_and_the_flat_ones_stay() {
        let dir = std::env::temp_dir().join(format!("damru-icon-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!((load(&dir), ALL[0].id), (CLASSIC, CLASSIC));
        assert!(get(CLASSIC).small.is_some());
        for id in ["classic", "graphite", "ocean", "violet", "paper"] {
            let flat = format!("flat-{id}");
            save(&dir, &flat);
            assert_eq!(load(&dir), flat);
            assert_ne!(get(&flat).png, get(id).png);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_dock_inset_keeps_the_size_and_centers_the_art() {
        let full = image::RgbaImage::from_pixel(256, 256, image::Rgba([200, 30, 30, 255]));
        let out = inset(&full, DOCK_BODY);
        assert_eq!(out.dimensions(), (256, 256));
        for (x, y) in [(0, 0), (255, 0), (0, 255), (255, 255), (10, 128)] {
            assert_eq!(out.get_pixel(x, y)[3], 0, "({x}, {y})");
        }
        assert_eq!(out.get_pixel(128, 128)[3], 255);
    }
}

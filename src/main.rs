#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

// First: its tr! is used everywhere after.
#[macro_use]
mod i18n;
mod account;
mod appicon;
mod art;
mod autostart;
mod awake;
mod browse;
mod backend;
mod bidi;
mod comments;
mod deeplink;
mod downloads;
mod dns;
mod extras;
mod feed;
#[cfg(target_os = "macos")]
mod dock_icon;
mod hotkeys;
mod images;
mod library;
mod link;
mod login;
#[cfg(target_os = "macos")]
mod macos;
mod media;
mod model;
mod mp4;
mod open;
mod player;
mod preset;
mod proxy;
mod renderer;
mod restart;
mod shader;
mod theme;
mod tray;
mod ui;
mod vault;
mod yt;

use std::sync::{Arc, OnceLock};

use crossbeam_channel::unbounded;

/// The app's name, as people see it: here, in `tr!` texts and in macos/Info.plist. It was Flick
/// at first, and its data folder, Keychain entries and dev hooks still go by that, so what was
/// kept under it stays.
pub const NAME: &str = "Damru";

/// Window size on first launch, and the smallest it may be (points).
pub const DEFAULT_SIZE: [f32; 2] = [1200.0, 780.0];
pub const MIN_SIZE: [f32; 2] = [760.0, 480.0];

fn main() -> eframe::Result {
    // glibc gives each thread that allocates its own heap (up to 8 per core), and what's freed
    // in one isn't reused by another; and it holds on to big blocks. Two heaps, and big blocks
    // back to the system at once. Before any thread starts; MALLOC_ARENA_MAX and
    // MALLOC_MMAP_THRESHOLD_ still set them.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        // SAFETY: only changes allocator settings, while the process is single-threaded.
        if std::env::var_os("MALLOC_ARENA_MAX").is_none() {
            unsafe { libc::mallopt(libc::M_ARENA_MAX, 2) };
        }
        if std::env::var_os("MALLOC_MMAP_THRESHOLD_").is_none() {
            unsafe { libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024) };
        }
    }
    // A relaunch: let the copy that started this one finish exiting.
    restart::wait_for_predecessor();
    // The sign-in window runs in a child process (see login.rs).
    let mut args = std::env::args_os().skip(1);
    if let (Some(flag), Some(dir)) = (args.next(), args.next())
        && flag == login::FLAG
    {
        // The parent hands its proxy setting down through the environment.
        proxy::init(std::path::Path::new(""));
        let language = args.next().and_then(|arg| arg.into_string().ok());
        i18n::init(language.as_deref());
        login::child_main(dir.into());
        return Ok(());
    }
    if let Some(link) = deeplink::from_args() {
        deeplink::push(link);
    }
    init_logging();
    dns::init(&data_dir());
    proxy::init(&data_dir());

    // Dev hook: FLICK_BACKGROUND opens the window off-screen, unfocused and off the
    // taskbar, so automated test runs don't pop up over whatever the user is doing.
    let background = std::env::var_os("FLICK_BACKGROUND").is_some();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(NAME)
        .with_app_id("flick")
        .with_inner_size(DEFAULT_SIZE)
        .with_min_inner_size(MIN_SIZE)
        // macOS: its frame, without its title strip; the traffic lights go on the app's
        // top row (see `ui::titlebar`).
        .with_fullsize_content_view(ui::titlebar_inset())
        .with_titlebar_shown(!ui::titlebar_inset())
        .with_title_shown(!ui::titlebar_inset())
        .with_icon(appicon::get(appicon::load(&data_dir())).icon_data().expect("bundled icons decode"));
    // What's drawn may be cut away, for the video in the view under it (`shader::cut`). Dev
    // hook: FLICK_FAKE_PICTURE cuts it with no video, to look at off a Mac.
    if cfg!(target_os = "macos") || std::env::var_os("FLICK_FAKE_PICTURE").is_some() {
        viewport = viewport.with_transparent(true);
    }
    if background {
        viewport = viewport.with_position([-4000.0, 0.0]).with_inner_size([1920.0, 1057.0]).with_active(false).with_taskbar(false);
    }
    // Started at sign-in: open without taking focus from whatever the user opened first,
    // also for the moment a start minimized or in the tray shows before it goes there.
    if autostart::launched() {
        viewport = viewport.with_active(false);
    }
    let renderer = renderer::init(&data_dir());
    let options = eframe::NativeOptions {
        viewport,
        renderer: match renderer {
            renderer::Renderer::OpenGl => eframe::Renderer::Glow,
            renderer::Renderer::Wgpu => eframe::Renderer::Wgpu,
        },
        persist_window: !background,
        // Settings live with the rest of the data: beside the portable exe, or a
        // FLICK_DATA_DIR profile (e.g. a clean signed-out one for screenshots).
        persistence_path: Some(data_dir().join("app.ron")),
        // No MSAA/depth/stencil: egui doesn't need them and they cost VRAM.
        multisampling: 0,
        depth_buffer: 0,
        stencil_buffer: 0,
        // Dev hooks: FLICK_FPS paces frames itself (see `ui::pace`), so vsync is off;
        // FLICK_NO_VSYNC turns it off as a driver forcing it off would.
        glow_options: eframe::egui_glow::GlowConfiguration {
            vsync: std::env::var_os("FLICK_FPS").is_none() && std::env::var_os("FLICK_NO_VSYNC").is_none(),
            ..Default::default()
        },
        wgpu_options: renderer::wgpu_options(),
        ..Default::default()
    };

    // Set once the window and GPU context are up: a GL error after that (a failed
    // `swap_buffers` an hour in) isn't one at start-up and shouldn't switch renderers.
    let started = std::cell::Cell::new(false);
    let run = eframe::run_native(
        "flick",
        options,
        Box::new(|cc| {
            started.set(true);
            // The fallback drew: keep it, as a wgpu failure keeps OpenGL, so later launches
            // don't fail on OpenGL first and Settings shows what's in use.
            if renderer::retry() == Some(renderer::Renderer::Wgpu) && cc.wgpu_render_state.is_some() {
                log::info!("renderer: {} works where OpenGL didn't; keeping it", renderer::api_name());
                let _ = renderer::save(&data_dir(), renderer::Renderer::Wgpu);
            }
            let language = cc.storage.and_then(|storage| storage.get_string("language")).filter(|l| !l.is_empty());
            // Set the locale before any background work can format its first message.
            i18n::init(language.as_deref());

            let ctx = cc.egui_ctx.clone();
            theme::install_style(&ctx);
            theme::install_fonts(&ctx, "inter");
            theme::warm_fonts(&ctx);

            // Background threads wake the UI through this; set once the context exists.
            static CTX: OnceLock<egui::Context> = OnceLock::new();
            let _ = CTX.set(ctx.clone());
            let wake = || {
                if let Some(c) = CTX.get() {
                    c.request_repaint();
                }
            };

            let volume = cc
                .storage
                .and_then(|s| s.get_string("volume"))
                .and_then(|v| v.parse().ok())
                .unwrap_or(0.8f32);
            // The slider goes by how loud it sounds unless that's turned off.
            let log_volume = cc.storage.and_then(|s| s.get_string("log_volume")).is_none_or(|v| v == "1");
            // Dev hook: FLICK_MUTE starts silent and never persists the volume.
            let volume = if std::env::var_os("FLICK_MUTE").is_some() { 0.0 } else { volume };

            let player = player::Player::new(volume, log_volume);

            let data_dir = data_dir();
            let (resp_tx, resp_rx) = unbounded();
            let backend = backend::Backend::new(data_dir, resp_tx, Arc::new(wake))?;

            egui_extras::install_image_loaders(&ctx);
            ctx.add_bytes_loader(Arc::new(images::HttpImages::new(backend.clone())));

            // Which GL driver this is, for reports of drawing problems.
            if let Some(gl) = cc.gl.as_ref() {
                use eframe::glow::HasContext;
                // SAFETY: plain string queries on the current context.
                let (vendor, renderer, version) =
                    unsafe { (gl.get_parameter_string(eframe::glow::VENDOR), gl.get_parameter_string(eframe::glow::RENDERER), gl.get_parameter_string(eframe::glow::VERSION)) };
                log::info!("gl: {renderer} ({version}, {vendor})");
            }

            let (media_tx, media_rx) = unbounded();
            #[cfg(target_os = "macos")]
            if let Ok(h) = raw_window_handle::HasWindowHandle::window_handle(cc)
                && let raw_window_handle::RawWindowHandle::AppKit(h) = h.as_raw()
            {
                ui::set_titlebar_view(h.ns_view.as_ptr());
            }
            // Settings… (⌘,), Close (⌘W), Quit and the Dock icon (see `macos`).
            #[cfg(target_os = "macos")]
            macos::install(wake);
            #[cfg(windows)]
            if let Ok(h) = raw_window_handle::HasWindowHandle::window_handle(cc)
                && let raw_window_handle::RawWindowHandle::Win32(h) = h.as_raw()
            {
                media::set_window(h.hwnd.get());
            }
            let media = Some(media::Media::new(media_tx, wake));

            if let Some(rs) = &cc.wgpu_render_state {
                let info = rs.adapter.get_info();
                log::info!("wgpu: {} ({:?}, driver {} {})", info.name, info.backend, info.driver, info.driver_info);
            }
            // The animated background needs the GPU context; without it the UI falls back
            // to a flat gradient.
            let shader = std::env::var_os("FLICK_NO_SHADER").is_none();
            if let Some(gl) = &cc.gl {
                shader::install_glass(gl);
                shader::install_hole(gl);
            } else if let Some(rs) = &cc.wgpu_render_state {
                shader::install_hole_wgpu(rs);
            }
            #[cfg(target_os = "macos")]
            player::back_window(cc);
            #[cfg(windows)]
            player::set_context(&cc.egui_ctx);
            let bg = match (&cc.gl, &cc.wgpu_render_state) {
                (Some(gl), _) if shader => shader::Background::new(gl).map_err(|e| log::warn!("background shader unavailable: {e:#}")).ok(),
                (_, Some(rs)) if shader => Some(shader::Background::new_wgpu(rs)),
                _ => None,
            };

            Ok(Box::new(ui::App::new(
                backend,
                player,
                ui::Channels { resp_rx, media_rx },
                media,
                bg,
                cc.storage,
                language,
            )))
        }),
    );
    // Start a fresh process on the other renderer: eframe's event loop and GPU state
    // cannot be reset after a failed start. Pass on this launch's arguments, such as a
    // link waiting to be opened.
    let relaunch_on = |on| {
        let args = renderer::retry_args(std::env::args_os().skip(1), on);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        std::env::current_exe().is_ok_and(|exe| restart::start_after_exit(&exe, &args))
    };
    if let Err(error) = &run {
        match renderer {
            renderer::Renderer::Wgpu if renderer::retry().is_some() => {
                log::error!("renderer: {} fallback failed: {error}", renderer::api_name());
            }
            // A wgpu window that won't open (no adapter, say) would fail the same way at
            // every launch: go back to OpenGL for this one and the next.
            renderer::Renderer::Wgpu if !started.get() && matches!(error, eframe::Error::Wgpu(_)) => {
                log::error!("renderer: {} failed to start ({error}); switching back to OpenGL", renderer::api_name());
                let _ = renderer::save(&data_dir(), renderer::Renderer::OpenGl);
                if relaunch_on(renderer::Renderer::OpenGl) {
                    return Ok(());
                }
            }
            renderer::Renderer::OpenGl if renderer::retry().is_some() => {
                log::error!("renderer: OpenGL fallback failed: {error}");
            }
            renderer::Renderer::OpenGl if !started.get()
                && renderer::retry().is_none()
                && matches!(error, eframe::Error::Glutin(_) | eframe::Error::NoGlutinConfigs(..) | eframe::Error::OpenGL(_))
                && renderer::available() =>
            {
                log::warn!("renderer: OpenGL failed to start ({error}); trying {}", renderer::api_name());
                if relaunch_on(renderer::Renderer::Wgpu) {
                    return Ok(());
                }
            }
            _ => log::error!("failed to start: {error}"),
        }
        log::logger().flush();
        // Only when the window never came up: an error later on (a failed `swap_buffers`
        // an hour in) isn't a start that failed.
        if !started.get() {
            show_startup_error(&error.to_string(), background);
        }
    }
    run
}

fn should_show_startup_dialog(background: bool, display: bool) -> bool {
    !background && display
}

fn has_display() -> bool {
    #[cfg(target_os = "linux")]
    {
        ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY"]
            .iter()
            .any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()))
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

fn startup_error_description(error: &str, log: Option<&std::path::Path>) -> String {
    match log {
        Some(path) => format!("{error}\n\n{}", tr!("window-startup-error-log", path = path.display().to_string())),
        None => error.to_owned(),
    }
}

fn show_startup_error(error: &str, background: bool) {
    if !should_show_startup_dialog(background, has_display()) {
        return;
    }
    // `run_native` may fail before its creation callback initializes localization.
    i18n::init(None);
    let log = log_file_path().filter(|path| path.exists());
    rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(tr!("window-startup-error-title"))
        .set_description(startup_error_description(error, log.as_deref()))
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
}

fn log_file_path() -> Option<std::path::PathBuf> {
    if let Some(path) = std::env::var_os("FLICK_LOG").filter(|p| !p.is_empty()) {
        return Some(path.into());
    }
    if cfg!(debug_assertions) {
        return None;
    }
    Some(data_dir().join("damru.log"))
}

/// Writes what it's given to `to` without what's the user's own: the log is attached to bug
/// reports, which anyone can read. The home folder, often named for its owner, is `~`, and the
/// addresses in network errors, which say what was watched, are left out.
struct Private<W> {
    to: W,
    home: String,
}

impl<W: std::io::Write> std::io::Write for Private<W> {
    /// The logger hands over a whole line at a time.
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut line = ui::without_urls(String::from_utf8_lossy(buf).into_owned());
        // As it is, as `{:?}` writes it, and as a file's address has it. (`/` is no one's.)
        if self.home.len() > 1 {
            for home in [self.home.replace('\\', "\\\\"), self.home.replace('\\', "/"), self.home.clone()] {
                line = line.replace(&home, "~");
            }
        }
        self.to.write_all(line.as_bytes())?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.to.flush()
    }
}

/// Log to stderr in debug builds; release builds have no console, so log to a file
/// next to the settings (overwritten each launch).
fn init_logging() {
    let mut builder = env_logger::Builder::from_env(
        // A test build can be made more talkative: FLICK_DEFAULT_LOG=warn,flick=debug cargo build.
        env_logger::Env::default().default_filter_or(option_env!("FLICK_DEFAULT_LOG").unwrap_or("warn,damru=info")),
    );
    if let Some(path) = log_file_path() {
        if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            let _ = std::fs::create_dir_all(dir);
        }
        // The last run's log too: reopening the app after a problem would otherwise wipe it.
        if std::env::var_os("FLICK_LOG").is_none_or(|v| v.is_empty()) {
            let dir = data_dir();
            let _ = std::fs::rename(dir.join("damru.log"), dir.join("damru.prev.log"));
        }
        if let Ok(file) = std::fs::File::create(&path) {
            let home = directories::BaseDirs::new().map(|d| d.home_dir().to_string_lossy().into_owned());
            builder.target(env_logger::Target::Pipe(Box::new(Private { to: file, home: home.unwrap_or_default() })));
        }
    }
    builder.init();
    // Panics in the log too: the default hook only writes to stderr, which an app opened
    // from the menu doesn't have, and some panics end the app.
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!("thread '{}' {info}", std::thread::current().name().unwrap_or("<unnamed>"));
        default(info);
    }));
}

/// Milliseconds since 1970, by the system clock (0 should it be set before then).
pub fn unix_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Seconds since 1970, by the system clock.
pub fn unix_secs() -> u64 {
    unix_ms() / 1000
}

/// Settings and caches: the user's app data. Dev hook: FLICK_DATA_DIR runs on a separate profile.
pub fn data_dir() -> std::path::PathBuf {
    match std::env::var_os("FLICK_DATA_DIR") {
        Some(d) => d.into(),
        None => directories::ProjectDirs::from("", "", "flick").expect("no home directory").data_dir().to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::{Private, should_show_startup_dialog, startup_error_description};
    use std::path::Path;

    #[test]
    fn the_log_leaves_out_the_users_home_and_searches() {
        use std::io::Write;
        let logged = |home: &str, line: &str| {
            let mut log = Private { to: Vec::new(), home: home.into() };
            log.write_all(line.as_bytes()).unwrap();
            String::from_utf8(log.to).unwrap()
        };
        let home = r"C:\Users\Zoë";
        assert_eq!(logged(home, "saved C:\\Users\\Zoë\\Music\\a.opus, Zoë\n"), "saved ~\\Music\\a.opus, Zoë\n");
        assert_eq!(logged(home, &format!("{:?}", Path::new(r"C:\Users\Zoë\a"))), r#""~\\a""#);
        assert_eq!(logged(home, "file:///C:/Users/Zoë/a"), "file:///~/a");
        assert_eq!(logged("/home/zoe", "open /home/zoe/.local/share: denied"), "open ~/.local/share: denied");
        assert_eq!(logged("/home/zoe", "lrclib: timed out for url (https://a.example/s?track_name=Song)\n"), "lrclib: timed out\n");
        assert_eq!(logged("/", "a/b"), "a/b");
        assert_eq!(logged("", "a/b"), "a/b");
    }

    #[test]
    fn startup_dialog_skips_background_and_headless_launches() {
        assert!(should_show_startup_dialog(false, true));
        assert!(!should_show_startup_dialog(true, true));
        assert!(!should_show_startup_dialog(false, false));
    }

    #[test]
    fn startup_error_description_includes_log_path_only_when_present() {
        assert_eq!(startup_error_description("OpenGL 2.0 required", None), "OpenGL 2.0 required");
        let with_log = startup_error_description("OpenGL 2.0 required", Some(Path::new("/tmp/damru.log")));
        assert!(with_log.contains("OpenGL 2.0 required"));
        assert!(with_log.contains("/tmp/damru.log"));
    }

}

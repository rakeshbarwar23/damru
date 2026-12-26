//! Settings › General › Open when you sign in (#504): the system starts the app with
//! [`FLAG`] when the user signs in, and the app opens in a window, minimized or in the
//! tray, as the setting says. The system only knows to start it; how it opens is read
//! from the settings at launch, so changing that needs no new entry.
//!
//! A launch agent in `~/Library/LaunchAgents`; only on a Mac.

use std::path::{Path, PathBuf};

/// What the system starts the app with, so it knows the user didn't.
pub const FLAG: &str = "--autostart";

/// How the app opens when the system starts it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Start {
    #[default]
    Off,
    Window,
    Minimized,
    Tray,
}

impl Start {
    pub const ALL: [Self; 4] = [Self::Off, Self::Window, Self::Minimized, Self::Tray];

    pub fn key(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Window => "window",
            Self::Minimized => "minimized",
            Self::Tray => "tray",
        }
    }

    pub fn from_key(key: &str) -> Self {
        Self::ALL.into_iter().find(|s| s.key() == key).unwrap_or_default()
    }
}

/// Whether the system started this launch (see [`FLAG`]).
pub fn launched() -> bool {
    std::env::args_os().skip(1).any(|a| a == FLAG)
}

/// Whether the app can put itself in the system's list here.
pub fn supported() -> bool {
    cfg!(any(target_os = "macos", windows))
}

/// Have the system start this copy when the user signs in, or no longer. Copies share
/// the one entry, so the last one that set it is the one that starts.
pub fn set(on: bool) -> anyhow::Result<()> {
    let exe = exe()?;
    log::info!("open when signing in: {}", if on { "on" } else { "off" });
    imp::set(on, &exe)
}

/// The file to start.
fn exe() -> anyhow::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    // A plist string can't hold one.
    if exe.to_string_lossy().contains(['\n', '\r']) {
        anyhow::bail!("its path has a line break in it");
    }
    Ok(exe)
}

#[cfg(target_os = "macos")]
mod imp {
    use std::path::{Path, PathBuf};

    pub fn set(on: bool, exe: &Path) -> anyhow::Result<()> {
        let home = std::env::var_os("HOME").map(PathBuf::from).ok_or_else(|| anyhow::anyhow!("no home folder"))?;
        let file = home.join("Library/LaunchAgents/app.flick.Flick.plist");
        let args = match crate::restart::bundle_of(exe) {
            // Unmoved out of quarantine, it runs from a random copy that's gone next time.
            Some(app) if on && app.to_string_lossy().contains("/AppTranslocation/") => {
                anyhow::bail!("move the app to Applications first")
            }
            // Through Launch Services, as the app and in the background, like Login Items.
            Some(app) => vec!["/usr/bin/open".into(), "-g".into(), "-a".into(), app.display().to_string(), "--args".into(), super::FLAG.into()],
            None => vec![exe.display().to_string(), super::FLAG.into()],
        };
        super::write_or_remove(&file, on.then(|| super::launch_agent(&args)))
    }
}

/// The user's own list of what starts with Windows, in the registry.
#[cfg(windows)]
mod imp {
    use std::os::windows::process::CommandExt;

    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    const NO_WINDOW: u32 = 0x0800_0000;

    pub fn set(on: bool, exe: &std::path::Path) -> anyhow::Result<()> {
        let reg = |args: &str| std::process::Command::new("reg").raw_arg(args).creation_flags(NO_WINDOW).output();
        if on {
            let out = reg(&format!(r#"add {KEY} /v Damru /t REG_SZ /f /d "\"{}\" {}""#, exe.display(), super::FLAG))?;
            anyhow::ensure!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr).trim());
        } else {
            // It isn't there: fine.
            reg(&format!("delete {KEY} /v Damru /f"))?;
        }
        Ok(())
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod imp {
    pub fn set(_: bool, _: &std::path::Path) -> anyhow::Result<()> {
        anyhow::bail!("not supported here")
    }
}

/// A file with this content, or none. Written beside it and moved into place, so the
/// desktop never reads half of one.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn write_or_remove(file: &Path, content: Option<String>) -> anyhow::Result<()> {
    match content {
        Some(content) if std::fs::read_to_string(file).is_ok_and(|c| c == content) => {}
        Some(content) => {
            std::fs::create_dir_all(file.parent().unwrap_or(Path::new(".")))?;
            let part = file.with_extension("part");
            std::fs::write(&part, content)?;
            std::fs::rename(&part, file)?;
        }
        None => match std::fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        },
    }
    Ok(())
}

/// The launch agent: run at sign-in, once.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn launch_agent(args: &[String]) -> String {
    let args: String = args
        .iter()
        .map(|a| format!("\t\t<string>{}</string>\n", a.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")))
        .collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\">\n<dict>\n\
         \t<key>Label</key>\n\t<string>app.flick.Flick</string>\n\
         \t<key>ProgramArguments</key>\n\t<array>\n{args}\t</array>\n\
         \t<key>RunAtLoad</key>\n\t<true/>\n\
         </dict>\n</plist>\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip() {
        for s in Start::ALL {
            assert_eq!(Start::from_key(s.key()), s);
        }
        assert_eq!(Start::from_key(""), Start::Off);
        assert_eq!(Start::from_key("later"), Start::Off);
    }

    #[test]
    fn the_launch_agent_escapes_the_path() {
        let plist = launch_agent(&["/usr/bin/open".into(), "-g".into(), "-a".into(), "/Applications/R&B <3.app".into(), "--args".into(), FLAG.into()]);
        let args = "\t<array>\n\t\t<string>/usr/bin/open</string>\n\t\t<string>-g</string>\n\t\t<string>-a</string>\n\t\t<string>/Applications/R&amp;B &lt;3.app</string>\n\t\t<string>--args</string>\n\t\t<string>--autostart</string>\n\t</array>\n";
        assert!(plist.contains(args), "{plist}");
    }

    #[test]
    fn an_entry_is_written_and_removed() {
        let dir = std::env::temp_dir().join(format!("ytm-autostart-{}", std::process::id()));
        let file = dir.join("autostart/flick.plist");
        write_or_remove(&file, Some("x".into())).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "x");
        write_or_remove(&file, None).unwrap();
        assert!(!file.exists());
        // Off twice is fine.
        write_or_remove(&file, None).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

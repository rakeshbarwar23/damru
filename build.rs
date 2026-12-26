// Embeds the built-in themes and the languages.
fn main() {
    icon();
    theme_presets();
    locales();
}

// Embed every built-in theme (assets/themes/presets/<id>.json) as a table of id and text.
fn theme_presets() {
    let dir = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("assets/themes/presets");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut entries: Vec<_> = std::fs::read_dir(&dir)
        .map(|rd| rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect())
        .unwrap_or_default();
    entries.sort();
    let mut out = String::from("&[\n");
    for p in entries {
        println!("cargo:rerun-if-changed={}", p.display());
        let id = p.file_stem().unwrap().to_string_lossy();
        out += &format!("    ({id:?}, include_str!({:?})),\n", p.display().to_string());
    }
    out += "]\n";
    std::fs::write(std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("theme_presets.rs"), out).unwrap();
}

// Embed every language's files (locales/<lang>/*.ftl) as a table of language and texts.
// src/i18n.rs reads only the ones a run shows.
fn locales() {
    let dir = std::path::Path::new(&std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("locales");
    println!("cargo:rerun-if-changed={}", dir.display());
    let windows = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|o| o == "windows");
    let mut langs: Vec<_> = std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_dir()).collect();
    langs.sort();
    let mut out = String::from("&[\n");
    for lang in langs {
        println!("cargo:rerun-if-changed={}", lang.display());
        let mut files: Vec<_> = std::fs::read_dir(&lang).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "ftl")).collect();
        files.sort();
        out += &format!("    ({:?}, &[\n", lang.file_name().unwrap().to_string_lossy());
        for p in files {
            println!("cargo:rerun-if-changed={}", p.display());
            if windows && lang.ends_with("en-US") {
                out += &format!("        {:?},\n", on_windows(&std::fs::read_to_string(&p).unwrap()));
            } else {
                out += &format!("        include_str!({:?}),\n", p.display().to_string());
            }
        }
        out += "    ]),\n";
    }
    out += "]\n";
    std::fs::write(std::path::Path::new(&std::env::var("OUT_DIR").unwrap()).join("locales.rs"), out).unwrap();
}

// What the texts, written for a Mac, say on Windows.
fn on_windows(text: &str) -> String {
    [
        ("your Mac's Keychain", "Windows Credential Manager"),
        ("Show in Finder", "Show in Explorer"),
        ("the Mac's Now Playing controls", "Windows' media controls"),
        ("on the window, in the Dock and in the menu bar", "on the window"),
        ("Close to the menu bar", "Close to the tray"),
        ("menu bar", "tray"),
        ("macOS plays the video", "Windows plays the video"),
        ("your Mac", "your PC"),
        ("this Mac", "this PC"),
        ("This Mac", "This PC"),
    ]
    .iter()
    .fold(text.to_owned(), |t, (mac, win)| t.replace(mac, win))
}

// The .exe's icon.
fn icon() {
    println!("cargo:rerun-if-changed=assets/icon/damru.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|o| o == "windows") {
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/icon/damru.ico").set("ProductName", "Damru").set("FileDescription", "Damru");
        r.compile().expect("the icon goes into the .exe");
    }
}

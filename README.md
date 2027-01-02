<p align="center"><img src="assets/icon/app-1024.png" width="128" alt="Damru's icon: a damru drum on its side, its left half a play button"></p>

# Damru

A small desktop app for watching YouTube videos on Mac and Windows, written in Rust with [egui](https://github.com/emilk/egui). It is not a browser in a wrapper: the interface is drawn by the app, and the video is played by the player that comes with your system.

**Independent and unofficial.** Damru is not made, endorsed or supported by YouTube or Google. See the [notice](https://rakeshbarwar23.github.io/damru/notice.html).

**[Website](https://rakeshbarwar23.github.io/damru/)** · **[Download 0.4.1](https://rakeshbarwar23.github.io/damru/)**

![Damru playing the animated film Spring in wide view](docs/screenshot.jpg)

<sub>A still from <i>Spring</i> by [Blender Studio](https://studio.blender.org), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/), cropped and placed in the app's real interface.</sub>

## Download

| File | For |
| --- | --- |
| [`Damru-0.4.1.dmg`](https://rakeshbarwar23.github.io/damru/downloads/Damru-0.4.1.dmg) | Macs with Apple silicon (M1 and later) |
| [`Damru-0.4.1-intel.dmg`](https://rakeshbarwar23.github.io/damru/downloads/Damru-0.4.1-intel.dmg) | Intel Macs. It holds both kinds, so it opens on Apple silicon too |
| [`Damru-0.4.1-windows.zip`](https://rakeshbarwar23.github.io/damru/downloads/Damru-0.4.1-windows.zip) | Windows, 64-bit |

Damru is built and used on an Apple silicon Mac. The Intel and Windows builds are new and have had little testing. If something breaks there, please [open an issue](https://github.com/rakeshbarwar23/damru/issues).

**Opening it the first time.** The app isn't notarized by Apple or signed for Windows, so both systems stop it once.

- Mac: drag Damru to Applications and open it. When macOS stops it, go to System Settings > Privacy & Security and choose Open Anyway.
- Windows: unzip the whole folder and keep `WebView2Loader.dll` beside `Damru.exe`. If SmartScreen appears, choose More info, then Run anyway.

## What it does

- Search, channels, subscriptions, history, likes, playlists and Watch later. Use it signed out with everything kept on your computer, or sign in with one or more Google accounts.
- Search with suggestions as you type, filters for kind, date and length, and playlists in the results.
- Channel pages with Videos, Shorts, Live and Playlists, sorting, and a search of their own.
- Back and forward that remember videos as well as pages. On a trackpad, swipe two fingers right to go back and left to go forward, on a video or a page.
- Point at a video for a moment and it gets ready, so it starts sooner.
- Wide view: press T and the picture takes the whole width of the window.
- Shorts on a page of their own: pick one from the feed, then move up and down between them, with the comments beside the video. You can also hide Shorts.
- Mixes made for you, topic chips on Home such as New to you, and a page for the charts and Hyped.
- Chapters on the seek bar with previews, subtitles, speed from 0.2 to 4x, loop, sleep timer, ambient mode, and a queue.
- The video stays in a corner while you browse, or pops out in a window of its own.
- [SponsorBlock](https://sponsor.ajay.app) skipping. It is asked with part of a scrambled video id, so it isn't told what you watch.
- Saving videos you have permission to keep, such as your own.
- Keyboard shortcuts, trackpad gestures and a command palette (Cmd+K, or Ctrl+K on Windows).

Playing in 4K is for Macs only and still new. On Windows, video plays in up to 1080p.

## Build it

You need [Rust](https://rustup.rs).

    cargo run --release    # try it
    sh make-app.sh         # Mac: put it in ~/Applications
    sh make-dmg.sh         # Mac: disk images for Apple silicon and Intel
    sh make-windows.sh     # Windows, built on a Mac or Linux with mingw-w64

The code runs on Linux too, for tests: there a clock stands in for the video player.

## Where it comes from, and the license

Damru (first called Flick) is a modified version of [ytm-rs (Aeri)](https://github.com/grapedjuice/ytm-rs), a YouTube Music app, taken at commit `31473eb0545bd738935f02a97db93c80f51e9ec9` and changed in December 2026: the music features were removed and a video player added. The reading of YouTube's pages follows [Linen](https://github.com/BugzySleeps/Linen).

It is free software under the GPL-3.0, like ytm-rs. See [`LICENSE`](LICENSE). The bundled fonts and the libraries in `vendor/` keep their own licenses, which lie beside them.

Damru is an independent project. It is not made, endorsed or supported by YouTube or Google, and YouTube is a trademark of Google LLC. It uses interfaces YouTube doesn't offer to other apps, so parts of it can stop working at any time. Follow YouTube's terms and the rights of the people whose videos you watch, and download only what you are allowed to.

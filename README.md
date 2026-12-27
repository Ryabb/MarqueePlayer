# Marquee Player

**A music player that puts album art first.** Your folders, Plex and Subsonic/Navidrome in one
library, on Windows, Linux and macOS.

[**Download**](https://github.com/OffbeatDX/MarqueePlayer/releases/latest) ·
[Arch Linux (AUR)](https://aur.archlinux.org/packages/marqueeplayer-bin) ·
[Docs](docs/README.md) · [Android app](android/README.md)

![Marquee Player: the Home page](docs/images/home.webp)

## Features

- **Your folders, right away.** Plays while it scans. Moved or renamed files keep their plays,
  favourites and playlist places.
- **Your server too.** Plex, Navidrome or Subsonic beside your local music, streamed at original
  quality or a lower MP3 bitrate. Choose whether to sync track favourites and report plays in Settings.
- **Sound left alone.** Gapless, ReplayGain, crossfade that keeps albums gapless, bit-perfect
  output (WASAPI exclusive, native PipeWire rates).
- **A real equalizer.** Up to 32 bands, one setting per device. Imports Equalizer APO, AutoEq,
  Room EQ Wizard and EasyEffects.
- **[Themes](docs/features/theming.md)** let you switch palettes, install your own and choose
  whether the accent follows the album cover. The visualizer follows what you hear.
- **Internet radio.** Your stations and the radio-browser.info directory.
- **[Plugins](docs/features/plugins.md)** others write add pages and features. Each runs in a
  sandbox, only once you allow it.
- **Listening stats.** What you played, and when.
- **Smart playlists.** Rules, search operators like `year:1990s -is:remote`, M3U import and export.
- **And more.** Synced lyrics, Last.fm, ListenBrainz, Discord, tag editing with undo, custom keys,
  screen-reader support.
- **Private by default.** Nothing goes online until you set a service up.

Plays Opus, Vorbis, FLAC, MP3, WAV, AIFF, AAC and ALAC. Details in the [docs](docs/README.md).

## A look around

<table>
<tr>
<td width="50%"><img src="docs/images/nowplaying.webp" alt="Now playing, with synced lyrics"><br><sub>Now playing, with synced lyrics</sub></td>
<td width="50%"><img src="docs/images/album.webp" alt="An album"><br><sub>An album</sub></td>
</tr>
<tr>
<td width="50%"><img src="docs/images/visualizer.webp" alt="Visualizer styles"><br><sub>Visualizer styles</sub></td>
<td width="50%"><img src="docs/images/equalizer.webp" alt="Equalizer"><br><sub>Equalizer</sub></td>
</tr>
<tr>
<td width="50%"><img src="docs/images/sound.webp" alt="Sound panel"><br><sub>Sound panel</sub></td>
<td width="50%"><img src="docs/images/radio.webp" alt="Internet radio"><br><sub>Internet radio</sub></td>
</tr>
<tr>
<td width="50%"><img src="docs/images/listening.webp" alt="Listening stats"><br><sub>Listening stats</sub></td>
<td width="50%"><img src="docs/images/settings.webp" alt="Settings"><br><sub>Settings</sub></td>
</tr>
</table>

<table>
<tr>
<td width="50%"><img src="docs/images/loop-nowplaying.webp" alt="Live lyrics and visualizer"><br><sub>Live lyrics and visualizer</sub></td>
<td width="50%"><img src="docs/images/loop-styles.webp" alt="Each visualizer style"><br><sub>Each visualizer style</sub></td>
</tr>
</table>

<details>
<summary>More in motion</summary>

<table>
<tr>
<td width="50%"><img src="docs/images/loop-eq.webp" alt="Equalizer curve"><br><sub>Equalizer curve</sub></td>
<td width="50%"><img src="docs/images/loop-sound.webp" alt="Sound panel"><br><sub>Sound panel</sub></td>
</tr>
<tr>
<td width="50%"><img src="docs/images/loop-sidebar.webp" alt="Sidebar"><br><sub>Sidebar</sub></td>
<td width="50%"><img src="docs/images/mini.webp" alt="Mini player"><br><sub>Mini player</sub></td>
</tr>
</table>

</details>

<sub>All music shown is made up ([how](docs/images/README.md)).</sub>

## Install

| System | Install |
| --- | --- |
| Windows | `-setup.exe`, or `-portable.zip` to run from any folder |
| Linux | `.AppImage` ([verify the signature](docs/linux.md#verifying-linux-downloads) when available, then `chmod +x` and run it) |
| [Arch Linux (x86_64)](docs/linux.md#arch-linux) | [Import the release key](docs/linux.md#verifying-linux-downloads) once, then install from the [AUR](https://aur.archlinux.org/packages/marqueeplayer-bin) with `paru -S marqueeplayer-bin` |
| macOS (Apple Silicon) | `.dmg`, not notarised: see [first launch](docs/macos.md#first-launch) |

Download the installers and standalone builds from [GitHub Releases](https://github.com/OffbeatDX/MarqueePlayer/releases/latest).
On first start, add a folder or a server. Your files are only read, unless you turn on tag editing.
Albums you [download from a server](docs/features/navidrome.md#downloading-albums) go in a folder you choose.

> macOS is new and less tested than Windows and Linux: [what to expect](docs/macos.md).

## Build

Needs Rust and CMake, plus a few packages on Linux and macOS ([details](docs/building.md)).

```sh
cargo run -p marquee-player --release   # run
cargo xtask check                       # checks to pass before a pull request
cargo xtask release                     # packages for this system, in dist/
```

Desktop: Rust and [Slint](https://slint.dev) in `crates/` ([architecture](docs/architecture.md)).
Android: a Gradle project in [android/](android/README.md).

## Contributing

Issues and pull requests are welcome: [CONTRIBUTING.md](CONTRIBUTING.md). Security problems:
[SECURITY.md](SECURITY.md).

## Licence

© 2026 Offbeat. [GPL-3.0-or-later](LICENSE), with no warranty. Third-party licences are in
`THIRD-PARTY-NOTICES.txt` in each package.

# Marquee Player

A music player for Windows, Linux and macOS that plays the music on your own drives (and your own
music server) and puts the album art first. No account needed.

## Which download

| Download | What it is |
| --- | --- |
| `MarqueePlayer-<version>-setup.exe` | Windows, installed: Start menu, Settings > Apps, "Open with" for your music files. Your library is kept in your user folders. |
| `MarqueePlayer-<version>-portable.zip` | Windows, portable: a folder you can put anywhere, a USB stick included. Your library is kept in that folder. Nothing is installed. |
| `MarqueePlayer-<version>-x86_64.AppImage` | Linux: one file to run. |
| `MarqueePlayer-<version>-macos-arm64.dmg` | macOS on Apple Silicon (M1 and later). |

## What you need

- **Windows**: Windows 11, or Windows 10 version 1809 or newer, 64-bit. Nothing else.
- **Linux**: a 64-bit desktop Linux from the last few years (Debian 12, Ubuntu 22.10, Fedora 36,
  Linux Mint 22, Pop!_OS 22.04 or newer, Arch, openSUSE Tumbleweed...), Wayland or X11, with
  libpipewire 0.3.50 or newer (Ubuntu 22.04 and Mint 21 are too old: the AppImage says so). The
  tray icon shows on KDE, and on GNOME with the AppIndicator extension. Japanese, Chinese or
  Korean titles need a CJK font (such as Noto Sans CJK).
- **macOS**: macOS 11 Big Sur or newer, Apple Silicon.

## "Windows protected your PC"

Marquee Player has no code-signing certificate, so SmartScreen may stop the installer or the
program the first time. Choose **More info**, then **Run anyway**, only for a file from the
project's own releases page (the address Settings > About gives). If your browser asks, choose
**Keep**.

## "Apple could not verify..." (macOS)

The app is not notarised by Apple, so macOS stops it the first time. Once:

- **macOS 15 Sequoia and later**: try to open it, then **System Settings > Privacy & Security >
  Open Anyway** beside Marquee Player, and confirm.
- **macOS 11 to 14**: right-click Marquee Player in Applications, **Open**, then **Open**.
- Or in Terminal: `xattr -dr com.apple.quarantine /Applications/MarqueePlayer.app`

Only for a file from the project's own releases page.

## Getting started

**Installed (Windows).** Run the setup: **for you only** (no administrator needed) or **for all
users**. To make Marquee Player open your music files on double-click, use Windows' **Default
apps** (offered at the end of setup, and in **Settings > System > Default app for music files**).

**Portable (Windows).** Extract the whole zip (**Extract All…**) where you like and run
`MarqueePlayer.exe`. `portable.txt` beside it keeps everything in the `Data` folder next to it;
copy the folder and your library comes with it. The folder must be writable. Delete
`portable.txt` to keep your files in your user folders instead.

**Linux.** Make the AppImage executable (`chmod +x MarqueePlayer-*.AppImage`) and run it. Without
FUSE, run it with `--appimage-extract-and-run`. For a menu entry, use your desktop's AppImage tool
(Gear Lever, AppImageLauncher). To keep its library beside it, make a folder named like the file
plus `.home`, or run it once with `--appimage-portable-home`.

**Arch Linux packages.** If you installed `marqueeplayer` or `marqueeplayer-bin`, start
Marquee Player from the applications menu or run `marqueeplayer`. Both packages use your
usual Linux library and settings. The licence and credits are in `/usr/share/doc/marquee-player/`.

**macOS.** Open the `.dmg` and drag Marquee Player onto Applications. Keys that use **Ctrl** use
**Command** (⌘). The menu bar icon (top right) is the tray icon.

**Then** add your music folder: the button on the empty Home page, or **Settings > Library > Add
folder**. Albums appear within seconds and play while the rest is read. You can quit, or press
**Stop**, at any time: the next start reads only the rest.

Your music folders are only read. Marquee Player never moves, renames or deletes your music
files, and writes into them only if you turn on tag editing. Albums you download from a server
are added to the folder you choose, and **Remove download** deletes only those.

Closing the window keeps the music playing from the tray (**Settings > System > Closing the
window** can make it quit). **Settings > System** also has **Start with Windows** (Linux: Start
with the system; macOS: Open at login). In the portable edition, turn it off before you move the
folder.

## Keys worth knowing

| Key | Does |
| --- | --- |
| `Space` | Play / pause |
| `←` / `→` | Back / forward 10 seconds |
| `Ctrl+←` / `Ctrl+→` | Previous / next track |
| `Ctrl+↑` / `Ctrl+↓` | Volume up / down |
| `M` | Mute |
| `N` | Now playing |
| `V` / `C` | Visualizer on and off / its next look |
| `/` or `Ctrl+F` | Search |
| `Alt+←` / `Alt+→` | Back / forward between pages |
| `Esc` | Close a panel, or go back |

**Settings > Keys** lists and changes every key. Right-click an album or a track for queue and
playlist actions; **View metadata** there says where every value of an album came from.

## What goes online

Nothing, until you use one of these:

| Feature | Sends |
| --- | --- |
| **Look up lyrics online** (Settings > Now playing; off) | A track's artist, title, album and length to LRCLIB (lrclib.net), for tracks without lyrics |
| The **Radio** page | Asks radio-browser.info for stations, with your searches, and counts a play of one of its stations; logos come from the stations' sites |
| A **music server** (Settings > Library > Server) | Requests to your Plex, Navidrome or Subsonic server; with Plex, also to plex.tv (signing in, finding your servers) |
| **Last.fm**, **ListenBrainz** (Settings > Connections) | What you play: artist, title, album, length, track number, the time and MusicBrainz ids |
| **Show on Discord** (Settings > Connections) | The playing track to the Discord app on your computer, which shows it on your profile |
| **Check for updates automatically** (Settings > About; off), and **Check now** there | Asks GitHub (api.github.com) for the latest release, at each start and once a day, with the app's name and version; nothing is downloaded |
| **Check for plugin updates** (Settings > Connections > Plugins; off), and **Update** there | Asks GitHub (api.github.com) once a day for the latest release of each plugin you turned on that names where its updates are published, with the app's name and version; **Update** downloads that release |
| A **plugin** (Settings > Connections > Plugins; off until you turn it on) | Requests and pictures, only to the hosts it lists and those you type for it, with what the plugin puts in them; one told what you play, what you search for or what plays from your queue, or that reads your library, may send that |

## Where your data is kept

| What | Installed (Windows) | Portable (Windows) |
| --- | --- | --- |
| Settings, theme, library (plays, favourites, playlists), sign-ins, the log, the tag-edit undo history, plugins (`plugins`) and what they store (`plugin-data`) | `%APPDATA%\MarqueePlayer` | `Data` beside `MarqueePlayer.exe` |
| Caches: covers, lyrics, logos, downloaded server tracks (safe to delete) | `%LOCALAPPDATA%\MarqueePlayer` | `Data\cache` |

Linux: `~/.config/marquee-player` (settings, theme, `plugins`), `~/.local/share/marquee-player`
(library, sign-ins, undo history, `plugin-data`), `~/.local/state/marquee-player` (log),
`~/.cache/marquee-player` (caches), or the same inside a portable AppImage's `.home` folder. macOS:
`~/Library/Application Support/MarqueePlayer`, caches in `~/Library/Caches/MarqueePlayer`.
**Settings > About** shows each with its size and **Open folder**.

- **Moving to another PC**: quit Marquee Player, copy the data folder to the same place there,
  and keep your music at the same paths (the library knows tracks by their paths). Portable:
  copy the whole folder.
- **Starting afresh**: quit, then rename or delete the data folder.

## Updating, and going back

**To update**, quit Marquee Player, then run the new setup, extract the new zip over the old
folder, replace the AppImage (renaming a `.home` folder with it), or replace the app in
Applications. On Arch, update the installed package with the new recipe.
When a new version changes the library's format, it first keeps a copy of the old
one as `library.v<number>.bak.db`.

**To go back**, install the earlier version. If it says the library is from a newer version:
with Marquee Player quit, rename `library.db` (for example to `library.newer.db`) and rename the
`library.v<number>.bak.db` copy to `library.db`. Changes made since the update are not in it.

## Uninstalling

- **Installed**: Windows' Settings > Apps > Installed apps > Marquee Player > **Uninstall**. It
  then asks whether to delete your library and settings too (**No** keeps them).
- **Portable**: turn off Start with Windows if on, then delete the folder.
- **Linux**: delete the AppImage (and its `.home` folder, or the folders above).
- **Arch Linux packages** use `sudo pacman -R marqueeplayer-bin` or `sudo pacman -R marqueeplayer`,
  depending on which package you installed. Your library and settings stay in your home folder.
- **macOS**: turn off Open at login if on, move the app to the Trash (and the two folders under
  `~/Library` to remove your library).

Your music files are never touched.

## If something goes wrong

**To ask for help**, use **Settings > About > Copy diagnostics** and paste it into an issue on
the project's page (the address Settings > About gives). It holds the version, your system, the
sound device, the library's size, a few settings and the end of the log, with your user name,
home folder and server address left out.

- **It closed with a message**: your library and settings are kept. Start it again and copy the
  diagnostics: they include the log of the run that went wrong.
- **No sound**: the pill says the device cannot be opened, and playback goes on once one is
  available. **Settings > Playback** shows and chooses the device.
- **"Can't play" or "stopped early"**: the file is damaged or incomplete. 5.1 AAC and HE-AAC
  files are the exception: the format is not supported, and the message says so.
- **It does not start, and says why**: the data folder is read-only or the disk is full; the
  library is damaged (**Yes** starts a new one and keeps the damaged file); it was last opened by
  a newer version (see "Updating, and going back"); or another program holds the library (another
  copy of Marquee Player, a backup or sync tool).
- **Settings came back to their defaults**, with a message naming them: the settings file could
  not be read. The rest is kept, and the old file is `settings.json.bad`.

## The fine print

Copyright © 2026 Offbeat. Marquee Player is free software under the GNU General Public License,
version 3 or later, with no warranty. `LICENSE.txt` has the licence (on Linux inside the AppImage
in `usr/share/doc/marquee-player`; on macOS in the app's `Contents/Resources`). The source code is
published with each release (Settings > About gives the address). `THIRD-PARTY-NOTICES.txt` lists
every open-source component with its licence.

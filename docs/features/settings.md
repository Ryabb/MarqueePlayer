# Settings and appearance

## Settings

One section at a time:

| Section | Holds |
| --- | --- |
| Library | Music folders, the music server (and Music from the server once there is one), tag editing |
| Playback | Output device, exclusive mode, crossfade, volume levelling, preamp, clipping protection, the limiter |
| Equalizer | See [Equalizer](playback.md#equalizer) |
| Now playing | Looking up lyrics online, the visualizer |
| Interface | [Appearance](theming.md), interface size, language, technical details, hiding the player bar, middle-click scrolling, home shelves, the sidebar |
| System | Closing the window, starting with the system, the default app for music files, the tray icon (the menu bar on macOS) |
| Connections | Last.fm, ListenBrainz, Discord, [plugins](plugins.md) |
| Keys | See [Keys](navigation.md#keys) |
| About | See [About](#about) |

- **Find a setting** searches every section by name or topic (`exclusive`, `tray`,
  `replaygain`, `edit tags`); Enter goes to it.
- A dot on a section means it needs you: missing tracks held back, a device not there, an
  exclusive-mode fallback, a service or server to sign in to again.
- Rows that do nothing on a platform are not shown (macOS has no exclusive mode).
- New installs: technical details on, online lyrics off (the Lyrics tab offers it once). An
  existing `settings.json` keeps its values.

## Interface size

Settings > Interface > Interface size scales the whole window, 70% to 200% (70, 80, 90, 100,
110, 125, 150, 175, 200).

- `Ctrl+=` / `Ctrl+-`, `Ctrl+0` for 100% (remappable), or Ctrl and the mouse wheel.
- A two-finger pinch on a touchscreen. A Windows precision touchpad pinch works as Ctrl and the
  wheel; Linux touchpad pinches do nothing.
- Kept across restarts; covers stay sharp at any size.

## Reduced motion & mini player

The player reads the desktop’s reduced motion setting at startup. Pages, sidebars, the player
bar and the accent then change immediately. Long titles stay still and show in full in a
tooltip. In the mini player, radio shows the station’s live or connection status in place of
track time. Previous and Next change stations, Stop and Play leave and rejoin the live stream,
and Tab skips seeking.

## Appearance

In **Settings > Interface > Appearance**, choose a bundled theme or select **Open themes
folder** and drop in a TOML file. To customise a bundled theme, edit its copy in
`themes/Bundled/`. The previews and the active theme update as files change.
**Restore default theme** returns to the original colours without replacing your edits. See the
[theming guide](theming.md) for locations, examples and the original `theme.toml` settings.

## Accent

**Use album artwork colours** follows the playing track's cover. A greyscale cover, missing
art or an empty player uses the theme's fallback colour. Turn it off for the fixed accent.
Until you use the switch, the original `[accent] source` in `theme.toml` applies.

## Glass

The sidebar, player bar, queue and pill blur the page behind them. `[glass]` in `theme.toml`
sets the strength (`blur`, 0 turns it off). The active theme supplies the tint. Without blur
the panels are near-opaque.

## About

Settings > About shows:

- the version, with **Copy** (one line for a bug report: name, version, OS version, the renderer);
- **Updates** (see [Updates](#updates));
- where the app keeps its files (settings, theme, database, caches, log), with sizes and
  **Open folder**;
- the library's totals (and, with a server, tracks in the folders, on the server and in both);
- the licence (GPL-3.0 or later), the source code's address and the open-source components used.

Nothing in About goes online except Updates.

### Updates

The app tells you when a newer release is published; it never downloads or installs one. Open
release page shows the release on GitHub, where you take the download for your edition
(portable, installer, AppImage, disk image) as the first time.

- **Check now** asks GitHub once, then says what it found: a newer version (with **Open
  release page**), the latest already, no release yet, or that GitHub could not be reached.
- **Check for updates automatically** (off unless turned on) checks a few seconds after start and
  then once a day (each hour looking whether a day has gone by since the last successful check).
  A newer version is announced once, in the pill ("Marquee Player 2026.12.3.1 is available: see
  Settings > About"). A failed automatic check says nothing.
- **The navigation pill** shows an accent download icon after Refresh library only while a newer
  version is known (found by either check); clicking it opens the release page, as Open release
  page does. Manual update checks live in Settings > About.
- **What is sent**: `GET https://api.github.com/repos/OffbeatDX/MarqueePlayer/releases/latest`
  with the client name `MarqueePlayer/<version>`, nothing else (no cookie, no id). GitHub sees
  the computer's address, as for any request. When it was last asked is kept in `settings.json`
  (`update_checked_at`), and the last version announced (`update_announced`).
- **Which release**: the newest published one (drafts and pre-releases never count), compared
  by number. The link opened is made from the repository and the release's tag, not taken from
  GitHub's answer. A development build (`-dev`) is offered releases dated after its build day.
- In bench and test builds `MP_UPDATES_API` sends the request to a stand-in instead
  (`crates/app/src/updates.rs`).

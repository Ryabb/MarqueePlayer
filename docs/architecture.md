# Architecture

## Layout

| Crate | What |
| --- | --- |
| `crates/player-core` | The audio engine, no UI: Symphonia decoding, its own libopus decoder, radio streams (`live.rs`), the output behind one `Device` interface (`output.rs`: WASAPI shared and exclusive on Windows, PipeWire with an ALSA fallback on Linux, Core Audio on macOS), gapless and MP4 trim, downmix, ReplayGain, the equalizer (`eq.rs`, `eq/`), crossfade, the resampler, the visualizer's tap and analysis (`spectrum.rs`) |
| `crates/library` | The library in SQLite: the folder scan (`scan.rs`, `scan/`; see [Scanning](features/library.md#scanning)), tags (lofty), names (`names.rs`), album grouping (`group.rs`), artists and genres (`relations.rs`), View metadata's reader (`meta.rs`, read-only), tag editing's checked writes (`edit/`, see [Tag editing](features/metadata.md#tag-editing)), the art cache, every query (`query.rs`), smart playlists and search operators (`smart/`), Listening's numbers (`stats.rs`), the folder watcher (`watch.rs`, `dirwatch.rs`) |
| `crates/http` | A small blocking HTTP client: WinHTTP on Windows, ureq with rustls elsewhere |
| `crates/subsonic` | Subsonic / OpenSubsonic client: token sign-in, typed reads, writes allowed by kind (`Writes`). Feature `mock`: a stand-in server for tests |
| `crates/lastfm` | Last.fm: signed calls, the auth flow, the durable scrobble queue |
| `crates/listenbrainz` | ListenBrainz: the API, the durable listen queue, rate-limit pacing. Feature `mock`: a stand-in for tests |
| `crates/lrclib` | LRCLIB lookups, their cache and thread |
| `crates/discord-ipc` | The Discord app's local IPC pipe, no network |
| `crates/md5` | MD5, for Last.fm signatures and Subsonic tokens |
| `crates/plugin-api` | What a plugin and the app say to each other: the `plugin.toml` manifest, the events and actions ([Writing a plugin](writing-plugins.md)) |
| `crates/plugin-host` | Runs a plugin's WebAssembly (wasmi): loads and checks the module, calls it within a time and memory budget, one worker thread per plugin with its timers, its requests only to the hosts it was allowed |
| `crates/plugin-sdk` | `marquee-plugin`, for writing a plugin in Rust: a trait, the macro that exports it, the app's functions as safe calls ([Writing it in Rust](writing-plugins.md#writing-it-in-rust)). Not part of the app |
| `plugins/` | The [plugins that come with the app](features/plugins.md#plugins-that-come-with-marquee-player), each a crate outside the workspace with its `plugin.toml` and the `plugin.wasm` `cargo xtask plugins` builds, which the app takes in |
| `crates/ui` | Compiles `crates/app/ui/*.slint` to Rust, in a crate of its own so it can be optimized for size ([Exe size](releases.md#exe-size)) |
| `crates/app` | The app: `src/` the wiring, `ui/` the Slint markup |
| `crates/bench-runner` | Runs every bench mode on fresh fixtures ([Testing](testing.md#the-bench-runner)) |
| `crates/xtask` | `cargo xtask`: build, check, bench, perf, media, release ([Building](building.md#build-and-run)) |
| `crates/patches` | Patched third-party crates ([crates/patches/README.md](../crates/patches/README.md)) |

### The app (`crates/app/src`)

Each folder is one area; its `mod.rs` says what each file does.

| File or folder | What |
| --- | --- |
| `main.rs`, `state.rs` | The window, the app state, and `wire`, which attaches every UI callback |
| `views.rs`, `nav.rs` | Filling the pages from the library (`views/reader.rs`: the Albums page and the browse indexes read off the UI thread); the back/forward history |
| `playback.rs`, `queue.rs`, `ticker.rs`, `session.rs` | Queue and engine glue, the queue itself, how often the UI ticks, the session kept across restarts |
| `covers.rs`, `rows.rs` | Covers decoded off the UI thread, lazily, within a memory budget; the track and queue models |
| `selection.rs`, `selected.rs`, `dnd.rs` | Choosing several rows (the model, then the app's side); drag and drop |
| `scanning.rs`, `activity.rs` | Background scans, the folder watcher; the progress on Home |
| `search.rs`, `stats.rs`, `mini.rs`, `zoom.rs`, `autoscroll.rs` | Search, the Listening page, the mini player, the interface size, middle-click scrolling |
| `output.rs`, `sound.rs`, `eq.rs`, `crossfade.rs` | Settings > Playback, the Sound panel's lists, Settings > Equalizer, when tracks crossfade |
| `menus.rs`, `explorer.rs`, `opener.rs`, `media.rs` | Context menus, Show in Explorer, files from outside, media keys and controls |
| `edition.rs`, `paths.rs`, `placement.rs`, `sidebar.rs`, `about.rs` | The edition running, where files are kept, the window's placement, the sidebar's entries, Settings > About |
| `crash.rs`, `logging.rs`, `wakes.rs` | Fatal errors, the log, wake-up counts (`MP_LOG=debug`) |
| `server/` | Plex and Subsonic servers: sign-in, sync, write-back, streaming, album downloads |
| `playlists/`, `metadata/`, `lyrics/`, `radio/`, `visualizer/` | Those features |
| `connections/` | Last.fm, ListenBrainz, Discord |
| `plugins/` | [Plugins](features/plugins.md): the plugins folder and those that come with the app, starting the allowed ones, their requests, storage and pages |
| `keys/`, `settings/`, `theme/`, `tray/` | Key bindings, settings.json, the [theme catalogue](features/theming.md), the tray icon (and the app icon's art) |
| `platform/` | The platform seam (below) |
| `bench/` | The measurement harness, `bench` feature only; one file per subject ([Testing](testing.md#the-bench-runner)) |

**The platform seam.** Everything the app asks of the system is one interface,
`platform/mod.rs`, implemented in `platform/windows/`, `platform/linux/` and `platform/macos/`
(with what Linux and macOS share in `platform/unix/`). Nothing outside it names a system. See
[Linux](linux.md#linux) and [macOS](macos.md#macos).

**The UI** (`crates/app/ui`): `theme.slint` the tokens, `stores.slint` the globals (one per area,
plus `Actions` for every callback), `types.slint` their structs, `widgets.slint` the controls,
`lists.slint` the shared lists, `chrome.slint` the sidebar, player bar and queue, `pages/` a file
per page (`pages/settings/` a file per section), `app.slint` the window. `crates/ui/build.rs`
compiles `app.slint`.

## Files

| What | Windows | Linux |
| --- | --- | --- |
| Settings (`settings.json`) | `%APPDATA%\MarqueePlayer` | `~/.config/marquee-player` |
| Personal settings and installed palettes (`theme.toml`, `themes/`) | `%APPDATA%\MarqueePlayer` | `~/.config/marquee-player` |
| Installed plugins (`plugins/`, a folder each) | `%APPDATA%\MarqueePlayer` | `~/.config/marquee-player` |
| Library database (`library.db`: plays, favourites, playlists, the queue, tags) | `%APPDATA%\MarqueePlayer` | `~/.local/share/marquee-player` |
| Log (`marquee-player.log`, and the previous run's `marquee-player.previous.log`) | `%APPDATA%\MarqueePlayer` | `~/.local/state/marquee-player` |
| Tag editing's undo journal and writes under way (`edits`) | `%APPDATA%\MarqueePlayer` | `~/.local/share/marquee-player` |
| Last.fm (`lastfm.json`, `scrobbles.json`), ListenBrainz (`listenbrainz.json`, `listens.json`), the server sign-in (`navidrome.json`, also for Plex); secrets sealed with DPAPI on Windows, mode 0600 elsewhere | `%APPDATA%\MarqueePlayer` | `~/.local/share/marquee-player` |
| Lyrics timing (`lyrics-offsets.json`), radio stations (`stations.json`), the files downloaded from a server (`downloads.json`) | `%APPDATA%\MarqueePlayer` | `~/.local/share/marquee-player` |
| What plugins store (`plugin-data/`, a `<id>.json` each) | `%APPDATA%\MarqueePlayer` | `~/.local/share/marquee-player` |
| Caches, safe to delete: covers (`art`), lyrics (`lyrics`), station logos (`stations`), server tracks (`stream`, cleared on sign-out), albums being downloaded (`downloads`, cleared on sign-out) | `%LOCALAPPDATA%\MarqueePlayer` | `~/.cache/marquee-player` |

- Linux follows the XDG base directories (`$XDG_CONFIG_HOME` and the rest, when absolute).
- macOS: `~/Library/Application Support/MarqueePlayer`, caches in `~/Library/Caches/MarqueePlayer`.
- `MP_DATA_DIR` puts everything in one folder, as the portable edition's `Data` folder and the
  AppImage's `.home` folder do ([Editions](releases.md#editions)).

## Themes

`Paths::themes()` places the [themes folder](features/theming.md#folder-locations) under
the resolved configuration directory. On startup `theme/catalog.rs` creates missing
copies of the eight bundled palettes and their notices in `themes/Bundled/` using
`create_new`. Each bundled ID maps to a stable filename there. Top-level TOML files
keep their separate `file:` IDs even when names coincide. Embedded copies supply
the colours when a bundled file is missing or unreadable at startup. The original
palette remains available for Restore if Default has been edited. Only the personal `theme.toml`
can set layout, type, motion and other preferences. Every palette inherits the same
built-in defaults. The selected ID and optional artwork switch live in `settings.json`.
An ID is looked up in the catalogue and never used to construct a path.

`theme/watch.rs` uses non-recursive `library::dirwatch` watches for the configuration
directory, `themes/` and `themes/Bundled/`. A worker groups rapid saves and reads the
files. The UI thread applies the snapshot against the current selection. An invalid
edit keeps the previous good palette. A removed bundled file uses its packaged colours.
A removed user theme falls back to Default until the file returns. `theme/accent.rs`
retains the playing cover's colour across switches and adjusts artwork contrast
for the current surfaces.
The Slint `Appearance` global connects the picker to the catalogue and `Theme` supplies
the active tokens to the window and visualizer.

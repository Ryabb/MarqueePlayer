# Testing

## The bench runner

`cargo xtask bench` builds the app with the bench harness, the fixture tools and
`crates/bench-runner` (at below-normal priority), runs the bench modes and prints one pass/fail
table. Arguments after `--` go to the runner; its exit code is the command's. On Linux run it in a
desktop session or `packaging/linux/headless-session.sh`.

    cargo xtask bench                                    # quick working loop (fast profile, parallel)
    cargo xtask bench -- --only skip,gapless             # named modes (overrides --quick)
    cargo xtask bench -- --changed                       # modes for uncommitted changes
    cargo xtask bench -- --for crates/app/src/visualizer # modes for a path
    cargo xtask bench -- --list
    cargo xtask bench --profile release --all            # full release pass (including long modes)

- **Default**: the `fast` profile, the long modes (`soak`, `bigscan`, `slowscan`) left out
  (`--quick`), pre-scanned library templates, and parallel-safe modes running at once (`--jobs`,
  up to 6). `--profile release --all` (built in `target/bench`) is the full pass before a release:
  frame and CPU timings and the bit-exact audio tests mean something only there.
- **Fixtures**: made the first time in `%TEMP%\mp-bench-fixtures` (marked `.mp-bench-fixtures`;
  the tool refuses any other place) by `cargo run --release -p library --example bench_fixtures --
  <dir>`: `core` (2,550 tracks), `formats`, `words`, `viz`, `messy` (240 albums), `messy120`,
  `meta`, `edit` (marked `.mp-edit-fixtures`), and `big` (about 29,000 tracks, 600 MB) the first
  time `bigscan` runs.
- **Isolation**: each mode has its own data folder, output folder and local mocks of LRCLIB and
  Last.fm on loopback ports (nothing leaves the machine), with `MP_VOLUME=0` and
  `MP_WINDOW=secondary`. Read-only modes read the fixtures in place; others get a copy-on-write
  clone. Templates (`<fixtures>/.mp-templates/<set>`) are invalidated by a rebuild or a fixture
  change. `--cold --jobs 1` reproduces a serial cold run.
- **`alone` modes** (in `MODES`, `crates/bench-runner`): those that time frames, CPU, idle
  wake-ups, audio or beats, or change the output device, run one at a time after the rest.
- **`--for` / `--changed`** map paths to modes by `PATH_RULES`; an unmapped path runs everything.
- **Verdicts**: a mode counts its failed checks (`bench::count_fail`) and exits with 3 if any.
  Exit 0 and no `[FAIL]` is PASS, 3 FAIL, 101 or "panicked" PANIC, other codes CRASH, too long HANG.
  Reports, snapshots and logs are kept in `%TEMP%\mp-bench-runs\<mode>`.

### The modes

Each mode is a file in `crates/app/src/bench/` whose module comment says what it checks; `cargo
xtask bench -- --list` lists them.

| Mode | Subject |
| --- | --- |
| `grid`, `sidebar`, `tour`, `covers` | Frame timings, the page tour and covers (`bench/mod.rs`) |
| `theme` | Personal file reload, picker keyboard navigation, persistence, visualizer preferences, file discovery and recovery, light theme snapshots (`bench/appearance.rs`). Requires a fresh disposable `MP_DATA_DIR` |
| `gapless`, `skip`, `skip-damaged` | Playback across tracks, skipping, a damaged file |
| `session-save`, `session-check`, `session`, `guard` | The session across restarts; the missing-tracks guard |
| `idle-paused`, `idle-stopped`, `viz-idle` | Nothing runs while idle |
| `playlist` | A 2,550-track playlist, Shuffle, name clashes, selecting several tracks |
| `phase4`, `phase5`, `phase5-open`, `cleanup` | Early pages; output devices, Last.fm, formats, files from outside; the player bar, queue, sorting, keys |
| `visualizer`, `viz-styles`, `viz-cost`, `viz-look`, `play-cost`, `perf` | The visualizer: looks, placements, cost, presets; what playing costs; `cargo xtask perf`'s scenes |
| `settings`, `about`, `details`, `details-off`, `metadata`, `editing` | Settings, About, technical details, View metadata, tag editing |
| `home`, `home-shelves`, `library`, `smart`, `stats` | Home, its shelves, the messy library, smart playlists and search operators, Listening |
| `eq`, `eq-paste`, `xfade-rates` | The equalizer, its copy and paste, crossfade across sample rates |
| `server`, `streaming`, `listenbrainz`, `radio` | A Navidrome stand-in, streaming from a mock, ListenBrainz, internet radio (all on 127.0.0.1) |
| `plugins` | Settings > Connections > Plugins, with plugins it writes itself: allowing (and forgetting one whose folder is gone), what one is told, its page (fields, switches, a notice, tiles with their pictures from a stand-in on 127.0.0.1, one sent on to another allowed stand-in shown and one sent elsewhere never asked for, pressed with the keyboard, a `*.` domain shown in its row as written), an artist page arranged (and left as the app arranges it once the plugin is off, even when its answer comes after), a section of Search (told again when typed on and back, an answer for another query left out), a page kept out of the sidebar (opened from its page in Settings and by `open_page`), its other page's entry under its name in the sidebar (folded away and back, not among the app's own, which follow a change of language) and left out from Settings > Interface, one that fails (and one that stops with an error on its page, which then leaves the sidebar), one that asks for more, one given hosts the user types (an address with a scheme refused, a typed host reached, kept when its plugin.toml is replaced, shown on its own page in Settings opened from its row, removed), one told the queue (which queue, how much is left, Repeat, a clear), one adding to it (a stopped queue topped up without starting, a song the library lacks named, the songs then ahead told by their IDs, a second add within a second refused, an add for a queue replaced since refused), one playing songs at a press (the queue replaced, the first playing), one adding to the menu of a song (its entry under its name, chosen: told the song, its answer played), one with a button in the queue panel (pressed, shown on as it answered, gone once off) and one on the player bar, one adding to the menus of albums, artists and playlists (an artist's tile without one opens none; chosen: told the album with the server's ID and its songs, an artist's songs, a playlist's in order, its answer played), one updated from a stand-in for GitHub (a release not signed with its key refused, a signed one put in its place), one turned off and on again at once, one with a page of settings (drawn on its own page in Settings while it runs, its switch told, turned off there without leaving), and Release sections, which comes with the app (listed off; allowed, an artist page in Albums and Live albums; Live albums switched off on its page of settings, the live album back in Albums) |
| `lyrics` | Lyrics timing, Copy, Save, the online offer |
| `autoscroll`, `tray`, `zoom`, `zoom-check`, `mini`, `mini-check`, `row-hover*` | Middle-click scrolling, the tray icon, interface size, mini player, row hover |
| `output-default` (Linux), `mac-chrome` (macOS) | The default device following PipeWire; the macOS title bar, status item and menu bar |
| `soak`, `bigscan`, `slowscan` | Long runs: three minutes of track changes, a 29,000-track first scan, a slow disk |
| `data-files`, `db-garbage`, `db-newer`, `db-flipped`, `data-readonly`, `two-instances`, `crash` | The app's own files damaged, a read-only data folder, two instances, a deliberate panic (run by the runner itself) |
| `readme` | The README's pictures (checks nothing; `cargo xtask media` runs it: [docs/images](images/README.md)) |

### Fixtures and timing tools

Make fixtures in an empty folder, never a music folder, and point `MP_MUSIC` at it:

    cargo run --release -p library --example meta_fixtures -- %TEMP%\mp-meta\music      # metadata
    cargo run --release -p library --example edit_fixtures -- %TEMP%\mp-edit\music      # editing (changed by the run)
    cargo run --release -p library --example messy_library -- %TEMP%\mp-messy\music     # home, library, smart (add a count: 120)
    cargo run --release -p library --example viz_fixtures -- %TEMP%\mp-viz\music        # viz-styles, viz-cost, viz-look
    cargo run --release -p library --example readme_fixtures -- <empty folder>          # readme
    cargo run --release -p library --example meta_dump -- "<a file>"                    # what View metadata reads

Timing and other tools:

    cargo run --release -p library --example smart_fixture -- %TEMP%\mp-smart\library.db 20000
    cargo run --release -p library --example smart_time -- %TEMP%\mp-smart\library.db
    cargo run --release -p library --example stats_fixture -- %TEMP%\mp-stats\library.db
    cargo run --release -p library --example stats_time -- %TEMP%\mp-stats\library.db
    cargo run --release -p library --example search_fixture -- %TEMP%\fixture.db 4000
    cargo run --release -p library --example search_time -- %TEMP%\fixture.db beyonce kameria "kasane teto"
    cargo run --release -p library --example browse_time -- <library.db> [artist]
    cargo run --release -p library --example artist_report -- <library.db>
    cargo run --release -p lrclib --example probe -- "<artist>" "<title>" "<album>" <seconds>
    cargo run --release -p library --example scan -- <db> <art-dir> <root>... [--changed <path>]...
    cargo run --release -p library --example accent_sheet -- <art dir> <out.png>          # covers and their accents
    cargo run --release -p player-core --example devices                                  # the output devices
    cargo run --release -p player-core --example play -- a.flac b.flac                    # gapless, by ear
    cargo run --release -p player-core --example seek_latency -- <file> [seeks]           # at volume 0

`cargo test -p player-core --release` checks gapless and seek against generated fixtures; with
`MP_REAL_ALBUM=<folder of .opus/.flac>` it also compares a real album, sample by sample, with
ffmpeg's libopus decode.

### The example plugin, and those that come with the app

`examples/plugins/hello` is a crate outside the workspace, so `cargo xtask check` never builds
it. After a change to `crates/plugin-api` or `crates/plugin-sdk`, run its test (on the SDK's
stand-ins for the app) and build its module, in its folder:

    cargo test
    rustup target add wasm32-unknown-unknown                # once
    cargo build --release --target wasm32-unknown-unknown

The plugins that come with the app (`plugins/<name>`, crates outside the workspace too) are
taken into the app as their folder's `plugin.wasm`. `cargo xtask check` runs each one's clippy
and tests and, where the wasm32 target is installed, checks that its `plugin.wasm` is what its
source builds. After a change to one, or to the SDK, build them again and commit the modules:

    cargo xtask plugins

### Visualizer traces

Ignored tests that write what the visualizer did, to judge motion without watching the window:

    # The halo: every frame's beat, tempo, pulse and ripples (trace.jsonl) and chosen frames as SVG
    ffmpeg -i track.flac -f f32le -ac 1 -ar 48000 track.pcm
    MP_TRACE_PCM=track.pcm MP_TRACE_OUT=<folder> MP_TRACE_FRAMES=12-12.7 cargo test -p marquee-player halo_trace -- --ignored

    # Saturn over made-up music (MP_TRACE_CASES: 120, 170, slow, quiet)
    MP_TRACE_OUT=<folder> cargo test -p marquee-player saturn_trace -- --ignored

    # The cost of building and parsing a frame's path text
    cargo test -p marquee-player --profile fast path_text_cost -- --ignored --nocapture

`MP_TRACE_STAGE=1300x1300x340` (width, height, hub) and `MP_TRACE_STRENGTH=0.85` apply to the halo.

## Measurement and test hooks

Development only. `MP_BENCH` and its companions, and the API overrides, need a build with the
`bench` feature or a test build; the rest work in every build. Only one instance runs per data
folder, so a run on another `MP_DATA_DIR` never touches the real one.

| Variable | Effect |
| --- | --- |
| `MP_DATA_DIR=<dir>` | Everything in one folder instead of `%APPDATA%` / `%LOCALAPPDATA%` |
| `MP_MUSIC=<dir>` | Add a library folder at start |
| `MP_VOLUME=0` | Start at this volume |
| `MP_LANG=en-GB` | The runner defaults to the source language so label checks are repeatable. Set another language for localized snapshots. |
| `MP_WINDOW=secondary` | Open maximized on a non-primary monitor, never taking the focus (Linux: maximized, no focus) |
| `MP_WINDOW_SLOT=k/n` | macOS, with `secondary`: stagger parallel windows so none is occluded |
| `--minimized`, `--version` (arguments) | Start in the tray; print `Marquee Player <version>` and exit |
| `MP_AUDIO=alsa` | Linux: ALSA's `default` device instead of PipeWire |
| `MP_LOG=debug` | More logging, and once a minute a `wake-ups a second` line (`wakes.rs`): the process's CPU as a share of a core, and per second the output thread's loop turns, a pull device's callbacks (Core Audio, PipeWire), UI ticks, visualizer and tray frames, winit events and the redraws asked of winit |
| `MP_REDUCED_MOTION=1\|0` | Stand in for the system's "show animations" setting |
| `MP_SLOW_DISK_MS=<ms>` | Every folder listed and file opened by the scanner takes this much longer (see [Scanning](features/library.md#scanning)) |
| `MP_SCAN_TIMING=1` | Print when each part of a scan ended and how long each batch held the database |
| `MP_VIZ_DRAW=none\|minimal` | Analyse without drawing, or draw a 1 px rectangle |
| `MP_VIZ_AA=all\|fills\|strokes\|passes\|none` | Which visualizer paths are anti-aliased (unset: `visualizer::aa_policy`) |
| `MP_HALO_SHAPE=square` | The halo follows a rounded square (tried and left out) |
| `MP_BARS_WITH=flash` | The bars' beat flash (off by default: too jarring) |
| `MP_LASTFM_API`, `MP_LISTENBRAINZ_API`, `MP_LRCLIB_API`, `MP_RADIO_DIRECTORY`, `MP_UPDATES_API` `=<url>` | Bench and test builds only: send those requests to a local mock. A release build ignores them |
| `MP_POWER=battery\|mains\|low-power` | macOS, bench and test builds: the power source for the visualizer's Auto frame rate |
| `MP_BENCH=<mode>` | Run a scripted mode, write results and snapshots to `MP_BENCH_OUT`, then quit (`bench/mod.rs`). Frame timings (`grid`, `sidebar`, `playlist`) come from Slint's rendering notifier (`unstable-wgpu-30`, turned on by the feature); `SLINT_BACKEND=winit-skia-opengl` with `--features bench-opengl` times OpenGL instead. Memory is the physical footprint on macOS, private bytes on Windows, resident size on Linux |
| `MP_BENCH_GRID_PAGE=genres`, `MP_BENCH_GRID_SIZE=<w>x<h>` | `grid`: scroll Genres; resize the client area first (`2560x1392` for a maximized 1440p window) |
| `MP_BENCH_IDLE_SECS`, `MP_BENCH_VIZ_SECS`, `MP_BENCH_TRAY_SECS`, `MP_BENCH_SOAK_SECS`, `MP_BENCH_MINI_SECS` `=<s>` | How long the idle, visualizer, tray, soak and mini rounds last |
| `MP_BENCH_VIZ_PART`, `MP_BENCH_VIZ_CASES`, `MP_BENCH_LOOK_PART` `=<list>` | Only these parts or cases of `viz-styles`, `viz-cost` / `play-cost`, `viz-look` |
| `MP_BENCH_DETAILS=off\|bar` | `details`: with the setting off; only the player bar's line and Sound panel |
| `MP_BENCH_PART=open` | `phase5`: only files from outside (`MP_BENCH_DROP`, `;`-separated paths) |
| `MP_BENCH_RADIO=page`, `MP_BENCH_RADIO_LOGOS=<folder>` | `radio`: only the Radio page part; serve that folder's `.png` files as logos |
| `MP_BENCH_EDITION=installed\|installed-all` | Act as the installed edition without registering anything |
| `MP_BENCH_STATS_AS_IS=1` | `stats`: first the page on the library as it came |
| `MP_BENCH_SKIP_ALBUM=<title>`, `MP_BENCH_MOVED=<text>` | `skip`: the album to play; `session-check`: the moved track's path must contain this |
| `MP_BENCH_QUIT_AFTER=<s>`, `MP_BENCH_QUIT_AT=<fraction>`, `MP_BENCH_STOP_AT=<fraction>` | `bigscan` can quit after a time or a share of the scan, or press Stop and Resume |
| `MP_BENCH_EXPECT_RESUME=1` | The second launch of `bigscan` and `slowscan` must find saved tracks and report that the interrupted scan resumed |
| `MP_BENCH_ANSWER=yes` | Start a new library after damage in the isolated `db-garbage` scenario |
| `MP_BENCH_ANSWER=restore` | Restore the newest validated backup in the same scenario |
| `MP_BENCH_REAL_CLIPBOARD=1` | Linux, `eq-paste`: also the real clipboard (private headless session only) |
| `MP_BENCH_DEVICE_NAMES=generic` | Name the sound devices "Speakers", "Headphones", "Output 3"... (`cargo xtask media` sets it) |
| `MP_BENCH_README_ONLY`, `_SIZE`, `_ZOOM`, `_FPS`, `_LOGOS`, `_SWITCH` | `readme`: only these pictures; window size (default 1600x1000); interface size; loop frame rate (30); logos folder; a language to change to after the album, which is taken again |
| `MP_PERF_SCENES`, `MP_PERF_SECS`, `MP_PERF_SETTLE_MS`, `MP_PERF_SOUND=made-up`, `MP_PERF_SNAP=<n>` | `perf`: the scenes, seconds measured (8) and settling (2500 ms); the made-up sound; a snapshot after frame n ([below](#comparing-two-builds-cargo-xtask-perf)) |

## Comparing two builds: cargo xtask perf

Is the working tree cheaper to draw than its base, by how much, and how sure is that:

    cargo xtask perf                              home and bars, against where this branch left master
    cargo xtask perf --base HEAD --scenes all     the uncommitted change, every scene
    cargo xtask perf --snap 300 --scenes bars     and whether both draw the same picture

**The builds.** The change is the working tree; the base is `--base <ref>`, else the merge base
with master, checked out in a detached worktree under `<target>/xtask-perf/base-src` (your checkout
is never touched). Both build at once on the `fast` profile with the bench feature, each in its
own target folder (one shared folder would keep the first checkout's UI). An older base gets this
checkout's `bench/perf.rs` grafted in, said in the output.

**The scenes** (`MP_BENCH=perf`), each settled 2.5 s and measured 8 s on the bench fixtures:
`home` (playing on Home), `np-off` (Now playing, visualizer off), `bars`, `halo` (behind the page),
`grid` (All albums scrolled at 2,400 px a second). The visualizer hears a sound made from its
frame number, so both builds draw the same frames; `--snap N` compares the pictures after frame N
pixel for pixel (a few pixels of the time label always differ). `--real-sound` uses the fixtures'
music instead.

**Why with the clock held.** On a Mac a CPU percentage counts time, not work: light periodic work
runs 4 to 5 times slower than the same work back to back. Two busy processes (`yes`) hold the clock
during measuring, and a cost is CPU time per frame (per second for `home` and `np-off`). Compare the
figures with each other, never with Activity Monitor. The display is kept awake (`caffeinate -d`).

**Watts.** A change can move work to the window server or the GPU, so those are read too. Where
`sudo -n` may run exactly the command below, a second pass reads the CPU's and GPU's watts. The
rule, made by the machine's owner (`sudo visudo -f /etc/sudoers.d/powermetrics`):

    <user> ALL=(root) NOPASSWD: /usr/bin/powermetrics --samplers cpu_power,gpu_power -i 1000 -n 10

`--confirm` adds the battery controller's whole-machine figure (about three minutes a scene).

**What a verdict means.** Passes alternate base and change. A difference counts only when it is
larger than the spread between rounds, larger than the floor, and the rounds do not overlap. The
floors (the tool's own noise with no change): 7% for the app's CPU, 10% and 4 points for the window
server, 10% and 10 points for the GPU, 10% for memory, 5% for watts. The verdict is the app's CPU's:
**cheaper**, **dearer** or **within the noise**; "moved, not saved" when the app is cheaper but the
window server or GPU dearer. `--rounds 4` when a difference sits near the floor; `--floor 3` on a
quiet machine whose rounds agree within a percent or two. `--rates-differ` compares cost a second
when the change draws at another frame rate on purpose. A verdict holds only for these scenes, on
this machine.

**It refuses rather than mislead.** Other work on the machine (from `iostat`, minus the app, the
busy processes and the window server) over one core, or half a core more on one side, makes a scene
"not trusted". A build that drew under half its frames is "not measured". A locked screen stops the
run. With no scene left to trust the exit code is 3.

**Output**: one table; the whole run as JSON in `<target>/xtask-perf/last.json` (and `--json FILE`);
logs and snapshots in `<temp>/mp-perf-runs`. A first run against a new base takes about three
minutes, later ones about two (four for every scene). On Windows and Linux only the app's own
figures are compared (untried there).

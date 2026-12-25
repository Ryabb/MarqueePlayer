# Navigation and keys

## The window

- **Sidebar** (left): slides in at the left edge or from ☰; `Ctrl+B` pins it. Home, Search and
  Now playing are at the top; then **LIBRARY** (Albums, Artists, Genres, Playlists), **LISTEN**
  (Radio, Listening), a group for each [plugin](plugins.md) with pages, headed by its name, your
  playlists under **PLAYLISTS** and your [radio stations](radio.md) under **STATIONS**.
  Settings stays at the foot; what does not fit above it scrolls. A click on a heading (or Enter
  or Space on it) folds its group away, and again brings it back; the sidebar remembers which
  are folded. A folded group's page stays on screen.
- **Queue** (right): slides in at the right edge or from the queue button; `Ctrl+Q` pins it.
  Drag rows to reorder, × to remove, double-click to play. Drop albums or tracks on it to insert
  them; a drop on the right edge appends.
- **The pill** (top left): ☰, Back, Forward and the page's name. History is per place: Back
  from an artist returns to the album you came from. On macOS the same controls sit in the
  title bar.
- **No title bar** (Windows): drag the top edge to move or snap, double-click to maximize.
  Minimize, maximize and close appear near the top right corner. Close hides to the tray
  (Settings > System > Closing the window can make it quit).
- **Hide the player bar while playing** (Settings > Interface): the bar slides away while music
  plays and comes back when the pointer reaches the bottom of the window.

Settings > Interface > Sidebar has a switch for each of Search, Now playing, Albums, Artists,
Genres, Playlists, Radio, Listening and each plugin page, and for the playlists and stations
lists. A page left out still opens from its key or links; a group with nothing left in it has
no heading.

## Browsing

- **Albums** sorts by artist, title, release date, date added or most played, either way
  round. The filter box narrows the grid as you type; Enter goes to the covers, Esc clears it.
- **Artists** lists every album artist; an artist's page has their albums, the albums they
  appear on and their most played tracks. A [plugin](plugins.md#artist-pages) may arrange the
  albums in sections of its own (singles and EPs apart, say).
- **Genres** and **Labels** open their albums.
- **Artists**, **Genres**, **Labels** and **Playlists** have name filters. Type part of a name
  to narrow the list. Case and accents are ignored. Esc clears the filter.
- Names sort in natural order ("Vol. 2" before "Vol. 10"), case ignored.
- **Search** ignores case and accents ("beyonce" finds "Beyoncé") and finds featured artists.
  **See all** opens a section in full.

## Search operators

The search box also takes operators. **?** beside it shows a short version of this table.

| Typed | Means |
| --- | --- |
| `artist:"nina simone"` | A field contains it: `artist` (featured too), `albumartist` (`aa`), `album`, `title`, `genre`, `label`, `format` (`codec`), `path` |
| `label:=ECM` | Exactly that |
| `live`, `"quoted phrase"` | A word in the title, an artist, the album or the album artist |
| `year:1994`, `year:1990..1999`, `year:1990s`, `year:>=2010`, `year:..1980` | Numbers: `year`, `plays`, `length`, `bitrate` (kbps), `samplerate` (kHz), `bitdepth`, `disc`, `track`; with `>`, `>=`, `<`, `<=`, `=`, `a..b` or `n+` |
| `length:<3:00`, `length:90s`, `length:5m..8m` | Lengths as `3:30`, `1:02:03`, `90s`, `5m`, `1h`, or minutes alone |
| `added:<30d`, `played:>1y`, `played:<2w` | In the last 30 days; longer ago than a year (never played included); `d`, `w`, `m`, `y` |
| `added:2024`, `added:2024-03`, `added:>2023`, `added:2023..2024-06`, `played:never` | A year, month or day; after, before, between |
| `is:favourite` (`favorite`, `fav`), `is:favalbum`, `is:local`, `is:remote`, `is:lossless`, `is:lossy`, `is:played`, `is:unplayed` | Flags; `is:remote` is a track only the server has |
| `playlist:"Road trip"` (`in:`) | In that playlist (ordinary or smart) |
| `-genre:live`, `-is:remote`, `-live` | Not |
| `genre:jazz OR genre:soul` | Either (`OR` or `\|`); binds its two neighbours |

- Terms are ANDed; there are no parentheses. Field names ignore case.
- A track missing the value (no year) matches neither `year:<2000` nor `-year:<2000`.
- Anything not understood (`year:85`, `has:lyrics`, `composer:`) is searched as text, and a line
  under the box says so.
- Results with operators list tracks (24, then **See all**), and albums or artists where every
  term applies to them.
- **Save as smart playlist** opens the smart playlist editor with the query's rules.

## Playlists

- **Add to playlist > New playlist…** asks for a name beside the menu and creates the playlist
  with what was right-clicked. A name in use offers to add to that playlist instead.
- On a playlist's page: drag rows (or `Alt+↑/↓`) to reorder, × or Delete to remove. Play,
  Shuffle, Rename, Export… and Delete.
- Drop albums, tracks or queue rows on a playlist in the sidebar to add them; on the Playlists
  heading to make a new one.
- Pointing at a playlist in the sidebar shows Play and Shuffle.
- Renaming or creating with a name already in use asks: **Keep both** (adds " (2)") or
  **Cancel**. Nothing is ever replaced.
- Track menus have **Show in Explorer** (Linux: file manager; macOS: Finder) and **View
  metadata** (see [Metadata](metadata.md#metadata)).

### Playlist files

- **Playlists > Import…** reads M3U or M3U8 files (also dropped on the window), each into a
  playlist named after the file (UTF-8, else Windows-1252). Entries match library tracks by
  path: either slash, any case, `file:///` URLs, and relative paths. The Playlists page lists
  entries that did not match.
- A file named like an existing playlist asks: **Replace** (keeps the playlist's place in
  shelves and rules), **Keep both** (the default) or **Cancel**. Over a smart playlist, only
  Keep both or Cancel.
- **Export…** saves M3U8 with absolute paths or paths relative to the file.

### Deleting and undoing

- Removing a music folder, signing out of a server and deleting a playlist (ordinary or smart)
  each open a confirmation prompt with no timer. **Cancel** has focus by default; `Esc` and
  clicking outside cancel.
- A deleted playlist can be restored from the **Undo** notice on the Playlists page until used,
  dismissed or the app closes.

## Selecting several tracks

Every track list and the queue take several rows, as a file manager does.

| Input | Does |
| --- | --- |
| Click, `Ctrl`+click, `Shift`+click | Choose a row; add or remove one; choose a range (`Ctrl+Shift`+click adds it) |
| `Ctrl+A` / `Esc` | Choose every row / none |
| `Shift`+arrows, Home, End, Page Up/Down | Stretch the selection |
| Right click on a chosen row | Menu for all of them: Play, Play next, Add to queue, Add to playlist, Remove, favourites |
| Drag | Moves them all, in order: to a playlist, the queue, or within a list as one block |
| `Delete` | Removes them from the playlist or queue (never from the library or disk) |

Files from outside the library cannot go in a playlist or be favourites; they are skipped and
counted. Opening another page clears the selection.

## Smart playlists

A playlist defined by rules; it always holds the tracks that match now.

**Rules.** Conditions joined by "all of" or "any of", with groups one level deep.

| Kind | Fields | Operators |
| --- | --- | --- |
| Text | title, album, file path | is, is not, contains, does not contain, starts with |
| Picked or typed | artist (featured too), album artist, genre, label, format | the same; "is" picks from the library |
| Number | year, play count, plays in the last N days/weeks/months/years, length, bitrate, sample rate, bit depth, disc, track | is, is not, at least, at most, between |
| Date | date added, last played | in the last, not in the last, before, after, between |
| Yes / no | favourite, favourite album, played, lossless, from the server | |
| Playlist | another playlist | is in, is not in |

- Text matches ignore case and accents, as search does.
- "Not in the last 6 months" includes tracks never played.
- **Order** by any field or random, either way round, with an optional **limit** by tracks,
  minutes or hours ("25 tracks chosen by most played"). Random keeps its order until
  **Reshuffle**.
- Contents update as the library, plays and favourites change. The queue does not change with it.
- A list cannot contain itself; a rule naming a deleted playlist matches nothing.
- Rules from a newer version are kept and match nothing; the page says which.
- Rules about ratings (from earlier versions) are dropped from "all of" lists; elsewhere they
  match nothing. Ratings are no longer kept.

**Where they show**: the sidebar, the Playlists page (with their rules in words), home shelves,
and their own page: Play, Shuffle, **Edit rules**, Reshuffle, Rename, Duplicate…, **Save as
ordinary playlist…**, Export and Delete. Their rows cannot be reordered or removed by hand.

**The editor** starts from a blank set or a starting point ("Recently added and unplayed",
"Favourites not heard in 6 months", "Most played this year", "Lossless only", "Two hours at
random"). It shows the match count and a preview, and refuses to save while a rule is
incomplete.

## Listening

**Listening** in the sidebar shows what you played in a week, a month, a year or all time; the
arrows go to the period before.

- A summary, with **Play your top 50** and the four most played albums.
- Hours, plays, artists and albums with their change from the period before; the current and
  longest streak; new artists.
- **When you listened** (with **Show as a table**), **Top artists**, **Top albums**, **Top
  tracks**, the **Listening clock**, **Genres**, **First listened** and **Forgotten
  favourites**.

**How it is counted.** A play counts at three quarters of the track or four minutes. Only plays
made here, of library tracks (server tracks included), count; nothing is read from a server or a
scrobbling service. Hours are the time actually heard; for plays from older versions the
track's length is used, marked "about". Times are local; weeks start on Monday. A track with
two genres counts half in each.

## Keys

Settings > Keys lists every remappable action. Click a key and press the new one: Esc cancels,
Delete removes the key, the arrow restores the default, **Reset all keys** restores every one.
A key another action has is never taken silently: Reassign or Cancel. Tooltips name the current
keys.

Remappable, with their default keys:

| Key | Does |
| --- | --- |
| `Space` | Play / pause |
| `←` / `→` | Seek 10 s |
| `Ctrl+←` / `Ctrl+→` | Previous / next track |
| `Ctrl+↑` / `Ctrl+↓` | Volume up / down 5% |
| `M` | Mute |
| `S` | Shuffle |
| `R` | Repeat: off, all, one |
| `L` | Favourite the playing track |
| `N` | Now playing (again: back) |
| `Y` | Lyrics on now playing (again: Up next) |
| `V` | Visualizer on / off |
| `C` | The visualizer's next look |
| `Shift+V` | Where the visualizer shows: behind the page, in the panel, full page |
| `/` and `Ctrl+F` | Search |
| `Alt+←` / `Alt+→`, mouse side buttons | Back / forward (side buttons are not remappable) |
| `Ctrl+B` / `Ctrl+Q` | Pin the sidebar / the queue (also in the search field) |
| `Ctrl+S` / `F2` | View metadata with tag editing on: review and save / edit the field at the cursor |
| `Ctrl+C` / `Ctrl+V` | Settings > Equalizer and Now playing: copy / paste the setting (never in a text field) |
| `G` / `H` | Synced lyrics 0.1 s earlier / later |
| `Ctrl+=` / `Ctrl+-` / `Ctrl+0` | [Interface size](settings.md#interface-size) larger / smaller / 100% |
| `Ctrl+M` (macOS `Option+Cmd+M`) | The [mini player](#mini-player) and back |

Fixed:

| Key | Does |
| --- | --- |
| `Esc` | Clear the selection; else close a sidebar; else back. In the mini player: the full window |
| `Tab` / `Shift+Tab` | Move between controls |
| `Enter` | Press the button; in a list, open or play |
| Arrows, `Home`, `End`, `Page Up/Down` | Move in a list or grid; change a focused slider |
| `Menu` or `Shift+F10` | The focused item's menu |
| `Delete` | Remove from the queue or the open playlist |
| `Alt+↑` / `Alt+↓` | Move the track in the open playlist |
| `Ctrl+A`, `C`, `V`, `X`, `Z`, `Y` | Text editing in a text field |
| `Ctrl+Shift+D` | Show the last side-button input (diagnosis) |

Keys bound to actions never act while you type in a text field. Media keys go through the
system's media controls. Every control has a screen-reader label; the focus shows as an accent
ring.

### The menu bar (macOS)

| Menu | Items |
| --- | --- |
| Marquee Player | About, Settings… (`Cmd+,`), Services, Hide, Hide Others, Show All, Quit |
| File | Add Music Folder…, New Playlist…, New Smart Playlist…, Close Window (`Cmd+W`) |
| Edit | Undo, Redo, Cut, Copy, Paste, Select All (passed to the focused control), Find |
| View | Show / Hide Sidebar, Pin Sidebar, Pin Queue, Back, Forward, Now Playing, Lyrics, Visualizer, Mini Player, Zoom In, Zoom Out, Actual Size, Full Screen |
| Controls | Play / Pause, Next, Previous, Volume Up, Volume Down, Mute, Shuffle, Repeat, Favourite |
| Window | Minimize (`Cmd+M`), Zoom, Bring All to Front |

Menus show an action's Command or Option key from Settings > Keys; plain keys work but are not
shown.

## Middle-click scrolling

As in web browsers: middle-click on anything that scrolls, then move the pointer to scroll
toward it, faster the further away. Any click, the wheel or Esc ends it. Settings > Interface >
Middle-click scrolling turns it off. Its speeds are in `theme.toml` (`[autoscroll]`).

## Mini player

The window collapsed into a 360 × 96 strip: cover, title, artist, previous, play / pause and
next. With the pointer on it: the time, a seek bar, and buttons for the full window, keep on top
and close. The wheel changes the volume.

- **In**: the player bar's button, `Ctrl+M` (`Option+Cmd+M` on macOS), or the tray menu.
- **Out**: the expand button, the same key, Esc, a double click, the tray, or the taskbar / Dock
  icon.
- Drag it anywhere; on Windows it snaps to corners and edge middles. It opens where it was left.
- **Keep on top** is on by default. Closed as the strip, the app opens as the strip again.
- The full window comes back exactly as it was.
- On Wayland there is no pin: the compositor places the window (use its "Always on Top").

## Tray icon

While music plays, the icon's bars bob (Settings > System > Animated tray icon; not on macOS).

| On the icon | Does |
| --- | --- |
| Click | Play or pause |
| Double click | Show or hide the window |
| Middle click | Next track |
| Wheel | Volume, 5% a notch |
| Right click | Play/Pause, Next, Previous, Show Marquee Player, Mini player, About, Quit |

A click waits the double-click time so a double click does not also play. Settings > System >
Clicking the tray icon can make a click show the window instead.

## Opening files from outside

- Files or folders on the command line play at once; a second launch hands them to the running
  app. Files outside the library are played, not added, and record no plays.
- Dropped on the window they play; dropped on the queue they are added to its end.
- Dropped `.m3u` / `.m3u8` files are imported as playlists (see
  [Playlist files](#playlist-files)).
- The installed Windows edition is in "Open with" for every format (see
  [Editions](../releases.md#editions)); the portable one registers nothing.

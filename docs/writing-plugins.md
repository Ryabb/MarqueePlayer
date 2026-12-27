# Writing a plugin

A plugin is a WebAssembly module with a `plugin.toml` beside it. One copy works on Windows,
Linux and macOS. The app runs it on a thread of its own, sends it events (a track started, a
page of its opened, a request answered) and carries out the actions it answers with (show a
page, send a request, set a timer). It sees nothing else: not the user's files, their settings
or another plugin's data. How plugins look to the people who use them is in
[Plugins](features/plugins.md).

This describes plugin API 1.

## Start from the example

[`examples/plugins/hello`](../examples/plugins/hello) is a whole plugin in Rust: a page with a
button that counts its presses, the count kept in storage. Its README says how to build and
install it. In short:

1. `rustup target add wasm32-unknown-unknown`
2. In its folder, `cargo build --release --target wasm32-unknown-unknown`.
3. Make a folder named `hello` in the [plugins folder](features/plugins.md#folder-locations)
   and copy `plugin.toml` into it, with the built `.wasm` file renamed `plugin.wasm`.
4. Start Marquee Player, turn the plugin on in Settings > Connections > Plugins, and open
   **Hello** in the sidebar.

[`plugins/release-sections`](../plugins/release-sections), which comes with the app, is a
fuller one: it arranges artist pages ([below](#artist-pages)) and has a page of settings
([Pages](#pages)) whose switches it keeps in storage.

The log (`marquee-player.log`, [where](architecture.md#files)) has a line for each plugin
found, started, refused or stopped, and each line a plugin logs, all starting `plugin <id>`. A
folder left out (one without a `plugin.toml` that reads, say) is logged by its name, on a line
starting `plugins:`.

## The manifest

`plugin.toml` says who the plugin is and what it asks to be allowed:

```toml
[plugin]
id = "now-playing-file"      # a-z, 0-9 and - (not first or last), 3 to 48; its folder's name
                             # (not one Windows keeps for a device: con, nul, com1 ...)
name = "Now playing to a file"
version = "1.0.0"
api = 1                      # the plugin API it was written for
author = "Someone"
description = "Writes the playing track to a text file."
entry = "plugin.wasm"        # the module, beside plugin.toml (this is the default)

[permissions]
network = ["api.example.com", "music.example:4600", "*.cdn.example.com", "$server"]
listening = true             # told what plays (below)
library = "read"             # none (the default) or read: sees the library (below)
search = true                # told what is searched, to add to Search's results (below)
queue = true                 # told what plays from the queue, may add to it or play (below)
user_network = "Your server's address"   # the user may type hosts for it in Settings (below)

[[pages]]                    # up to 8, each with an entry in the sidebar
id = "picks"
title = "Picks"
icon = "sparkle"             # one of the app's own (below); a plain one otherwise

[[pages]]
id = "account"
title = "Account"
sidebar = false              # no entry in the sidebar (below)

[[pages]]
id = "options"
title = "Options"
settings = true              # drawn on its own page in Settings (below); one at most

[[controls]]                 # what it adds to the app's own places (below)
id = "radio"
label = "Start radio"
place = "song"               # an entry in the menu of a song; "album", "artist", "playlist"

[[controls]]
id = "keep"
label = "Keep going"
place = "queue"              # a button in the queue panel; "player": on the player bar
icon = "radio"

[update]                     # optional: where its updates are published
repository = "someone/now-playing-file"
key = "RWS3TAmSPWhWszrIaLaSSFDokObQrRCHcHFpAufcYTIs7xp70THJWXxC"
```

- `network` lists up to 16 host names, with a port when it is not the scheme's own. `$server`
  means whichever music server the user is signed in to. Requests go nowhere else. An IPv4
  address is written as four plain numbers (`192.0.2.1`); one written any other way
  (`3221225985`, `0xc0.0.2.1`) is refused.
- `user_network` labels a field on the plugin's page in Settings where the user types a host of
  their own (their server, say) and allows it, up to 4. Those hosts are the user's: they are
  kept in the app's settings, not in `plugin.toml`, so an update keeps them. The plugin is told
  them with `hosts_changed`; see [Network](#network).
- Text is cut at these lengths, in characters: `name` 60, `version` 32, `author` 60,
  `description` 500, a page's `title` 40 and `icon` 32, a control's `label` 40, `user_network`
  60.
- Ask for no more than the plugin needs: the user sees each permission before turning it on,
  and an update that asks for more stays off until they allow that too.
- `[update]` names a GitHub repository (`owner/name`) and the minisign public key (the second
  line of its `.pub` file) that every update must be signed with; see [Updates](#updates).
- A manifest larger than 64 KiB, an `api` newer than the app speaks, or an ID, entry or host
  that is not plain is refused, and the reason is given. Keys the app does not know are
  listed in the log (the first 20) and otherwise left alone, so a plugin written for a later
  version still loads where it can.

## Writing it in Rust

`crates/plugin-sdk` (the crate `marquee-plugin`) does the module's side of the exchange
[below](#how-a-module-talks-to-the-app): a plugin is a type that answers each event with its
actions, and `export!` makes it the module's.

```rust
use marquee_plugin::{Action, Event, Plugin, notify};

#[derive(Default)]
struct Hello;

impl Plugin for Hello {
    fn event(&mut self, event: Event) -> Vec<Action> {
        match event {
            Event::Started { .. } => vec![notify("Hello")],
            _ => vec![],
        }
    }
}

marquee_plugin::export!(Hello);
```

- The crate is a `cdylib`, built with `cargo build --release --target wasm32-unknown-unknown`.
- Events and actions are `plugin_api`'s types; `notify`, `show_page` and `open_page` make the
  actions most used, and `marquee_plugin::ui` has short ways to make a page's nodes (`section`,
  `text`, `button`).
- `log` (and `error`, `warn`, `info`, `debug`), `now`, `random` and `storage::{get, set,
  remove}` call the app's functions. `storage::set` answers `Err(Refused)` for what the app
  would not keep, checked before it is sent.
- A panic is logged as an error, and the module then stops. An event of a later app than the
  plugin was built for comes to it as `Event::Unknown`, so a `match` needs a `_` arm. One that
  does not read is logged and not passed on, and actions past the 256 the app takes in one
  reply are left out with a warning in the log.
- Built for anything but `wasm32`, the app's functions are stand-ins (standard error, the
  clock, storage in memory for each thread), so a plugin's logic can be tested with
  `cargo test`.

The SDK is under GPL-3.0-or-later, as the app is. The example depends on it by path; a plugin
in a repository of its own depends on it by git, at a fixed commit:

```toml
[dependencies]
marquee-plugin = { git = "https://github.com/OffbeatDX/MarqueePlayer", rev = "<commit>" }
```

## How a module talks to the app

Any language that compiles to `wasm32-unknown-unknown` works (Rust, C, Zig, TinyGo,
AssemblyScript); a module built for WASI is refused, with that reason. The module and the app
exchange JSON through the module's memory:

- it exports `memory`, `mp_alloc(len: i32) -> i32` and `mp_event(ptr: i32, len: i32) -> i64`,
  and may export `mp_free(ptr: i32, len: i32)`;
- for each message the app calls `mp_alloc` for room, writes the message there (the module
  owns it from then on), and calls `mp_event`, which answers where its reply is:
  `ptr << 32 | len`;
- the app copies the reply at once, then hands it to `mp_free` when there is one.

It may import these from module `marquee`, and nothing else:

| Function | What |
| --- | --- |
| `log(level: i32, ptr: i32, len: i32)` | A line in the app's log (1 error to 5 trace), cut at 2000 characters; at most 120 a minute. The log goes into Copy diagnostics, so never log a token, a password or what a secret field held |
| `now() -> i64` | Milliseconds since 1970 |
| `random(ptr: i32, len: i32)` | Fills the buffer from the system's secure random source |
| `storage_get(ptr: i32, len: i32) -> i64` | A key's value, placed with `mp_alloc`, as `ptr << 32 \| len`; -1 when there is none, or the key is not one. Called from `mp_alloc` itself, it stops the module |
| `storage_set(kp: i32, kl: i32, vp: i32, vl: i32) -> i32` | Keep a value (UTF-8, up to 1 MiB) under a key (1 to 64 of `a-z 0-9 - _ . :`); 0 when kept, 1 when refused |
| `storage_remove(ptr: i32, len: i32)` | Forget a key |

A call past one of these limits is refused, and the log says why, within the same 120 lines a
minute: a key or value that is not kept is answered 1 (or -1), and a long line is cut. Each
call may use a fixed amount of work, about a second and a half on a fast machine; an ordinary
one uses a ten-thousandth of it. There is no limit over many calls: a plugin that uses all of
each, at every timer, keeps one of the computer's cores busy while it runs, and only turning
it off stops that. The app's functions count towards it by the bytes they read
or write (`now` by a little each time), and a `storage_set` or `storage_remove` uses a
hundredth of it, so one call keeps at most about a hundred values. What it keeps is written to
its file once, when the call is over; past 64 MiB written in a minute, the rest is written when
the minute is over, or as it stops. Its memory is capped at 64 MiB, each of its tables at
100,000 elements, and what it stores at 8 MiB in all, counted as its file holds it (each key
and value a JSON string).

A module larger than 32 MiB is not loaded. A module is stopped, and not called again, when a
call takes longer than its work allows, stops with an error (a Rust `panic!`, an
`unreachable`) or passes the app a pointer outside its own memory, or when its reply is not
JSON, is larger than 4 MiB or holds more than 256 actions. An empty reply is nothing to do.

## Events and actions

The app sends a plugin one event at a time, each a JSON object with a `type`, and the plugin
answers each with a list of actions. A plugin slower than the events come, 256 of them behind,
misses those after until it catches up (the log says how many), but for `queue_added` and
`refused`:

```json
{"type": "timer", "id": "poll"}
```
```json
{"actions": [{"type": "notify", "text": "Something new"}, {"type": "set_timer", "id": "poll", "after": 60000}]}
```

Nothing waits: a timer comes back later as a `timer` event and a request's answer as an
`http_done` with the request's `id`, so a plugin never holds up the app. A plugin with no
timer set uses no time at all until it is sent something.

| Event | When |
| --- | --- |
| `started` | First, once the module is loaded, with the `api` the app speaks |
| `timer` | A timer it set fired |
| `hosts_changed` | After `started`, to a plugin with `user_network`: the `hosts` the user typed for it and allowed, each `host` or `host:port`, as in `network`. A change starts the plugin again, so it is told them again |
| `server_changed` | The user signed in to a music server, to another, or out; also after `started` when signed in. Its `server` has a `kind`, `subsonic` or `plex`, and a `url` given only to a plugin allowed `$server`; it is `null` when signed out |
| `track_started` | A track started (never a radio station): its `track`, with a `title`, `artist`, `album`, `album_artist`, `duration` in seconds, `library_id` (0 for a file from outside the library) and, for a server's track, `remote_id`. Only with `listening` |
| `play_counted` | The track was heard long enough to count as a play, by the rule plays are counted and scrobbled by: its `track`, as in `track_started`. Only with `listening` |
| `paused`, `resumed` | Only with `listening`. A station is never told: while one plays, the queue's track is `paused` |
| `page_opened` | One of its pages was opened: its `page`; what it shows is up to date once the plugin shows it again |
| `pressed` | A button or tile on one of its pages was pressed: the `page` and its `id`; `page` is `$search` for one in its section of [Search](#search), and so for `submitted` and `toggled`; `$queue` or `$player` for its button in the queue panel or on the player bar ([Controls](#controls)) |
| `submitted` | Enter was pressed in a field on one of its pages: the `page`, the field's `id` and the `value` it held (at most 8192 characters) |
| `toggled` | A switch on one of its pages was turned: the `page`, the switch's `id`, and `on` |
| `menu_chosen` | One of its entries in the menu of a song was chosen: the entry's `id` and the `track`, as in `track_started` (see [Controls](#controls)) |
| `songs_chosen` | One of its entries in the menu of an album, an artist or a playlist was chosen: the entry's `id`, the `place`, the `name`, an album's `remote_id`, and its `tracks`, the first 100 (see [Controls](#controls)) |
| `artist_opened` | An artist's page was opened, or was open when the plugin started: the artist's key (`artist`, which `arrange_artist` gives back), `name`, and `albums`, each with its `id`, `title`, `year`, `release_type` (as tagged: the primary type, then any secondary ones, joined with `; `, such as `album; live`) and whether the artist only `appears` on it. Only with `library` (see [Artist pages](#artist-pages)) |
| `searched` | What is searched for, once typing has stopped (and as the plugin starts, what was searched last): the `query`, 2 to 100 characters; empty when the search is cleared or uses operators. Only with `search` (see [Search](#search)) |
| `queue_changed` | The queue, after `started` and whenever it changes: which `queue` it is, how many tracks are `ahead` and the server's IDs of those that have one (`upcoming`), whether `repeat` is on, and the `current` track (as in `track_started`, or `null`). Never while a radio station plays. Only with `queue` (see [The queue](#the-queue)) |
| `queue_added` | The answer to its `queue_add` or `queue_play`: the `queue`, how many songs were `added`, and the IDs the library does not have (`missing`). Only with `queue` |
| `http_done` | A request it made was answered: the request's `id` and a `result` that is `ok` (with `status`, `headers` and `body`), `refused` or `failed` (each with `why`), as below. A body that is not text is `failed`. Header names are in lower case; a repeated one is joined with `, `, but `set-cookie` with a line break |
| `language_changed` | The `language` the app shows (BCP 47: `en-GB`, `fr`, `zh-Hans`), after `started` and whenever it is changed. A plugin's text is shown as it gives it, so this is how it writes in the user's language |
| `refused` | An action of its last reply was not carried out: its `action` (type) and `why`. Not for a request `http_done` answers (only for an `http` action that cannot be read, without a `method` say), nor for the reply to a `refused`; at most 8 for one reply |
| `stopping` | Last, before the app quits or the plugin is turned off; events still waiting, timers due and refusals not yet told are not sent, nor are requests in the reply to the event under way |

A request's `result` holds one of the three, by name:

```json
{"type": "http_done", "id": "latest", "result": {"ok": {"status": 200, "headers": {"content-type": "application/json"}, "body": "{\"albums\": []}"}}}
```
```json
{"type": "http_done", "id": "latest", "result": {"failed": {"why": "a body that is not text"}}}
```

| Action | What |
| --- | --- |
| `http` | A request: an `id`, `method`, `url`, `headers`, a text `body` and a `timeout` in seconds (see [Network](#network)) |
| `set_timer`, `cancel_timer` | Once after `after` ms, then every `every` ms if given; never sooner than 250 ms, at most 32 |
| `notify` | A short message at the bottom of the window, after the plugin's name ("Picks: Something new"), cut at 200 characters |
| `show_page` | What one of its pages shows (see [Pages](#pages)) |
| `open_page` | One of its pages opened on screen, by its `page` ID, as its entry would; only in answer to a `pressed`, `submitted`, `menu_chosen` or `songs_chosen` (see [Pages](#pages)) |
| `arrange_artist` | The sections of an artist's page (see [Artist pages](#artist-pages)). Only with `library` |
| `show_search` | Its section of Search's results for a `query`, as nodes in `children` (see [Search](#search)). Only with `search` |
| `queue_add` | Songs added to the end of the `queue` it was told, by the music server's IDs (`remote_ids`, 1 to 50); never starts playback (see [The queue](#the-queue)). Only with `queue` |
| `queue_play` | Songs played in place of the queue, from the first, by the music server's IDs (`remote_ids`, 1 to 50); only in answer to a `pressed`, `submitted`, `menu_chosen` or `songs_chosen` (see [The queue](#the-queue)). Only with `queue` |
| `set_control` | One of its buttons (`[[controls]]` in the queue panel or on the player bar) shown `on`, as a switch is, or off, by its `id`; any other `id` is refused (see [Controls](#controls)) |

An action the app does not know, or one it refuses (a `show_page` for a page the manifest does
not list, say), is left out and logged, the plugin is told with `refused`, and the reply's
other actions still run. Of a reply's `show_page`s for one page, `arrange_artist`s for one
artist, `show_search`s, `open_page`s, `notify`s, `queue_add`s, `queue_play`s and `set_control`s
for one button, only the last is carried out. The other way
round, a plugin should leave alone an event `type` and fields it does not know: a later app may
send more of both. IDs (of timers, requests, pages and nodes) are 1 to 64 of `a-z 0-9 - _ . :`.
Text the app shows loses the unseen characters that change how text reads (direction
overrides and isolates, zero-width spaces, fillers drawn as nothing), each run of line breaks,
other control characters and spaces in it becomes one space, and it is trimmed. A field's
`value` loses control and unseen characters but keeps its spaces. Each kind of text is cut at
a length of its own, given with the manifest's keys and the page's nodes below.

## Network

A plugin reaches only the hosts its manifest's `network` lists and the user allowed, and those
the user typed for it (`user_network`), over `http://` or `https://`. An entry of `*.` and a
domain of two labels or more (`*.cdn.example.com`) reaches every host under that domain, at
any depth (`a.cdn.example.com`, `b.eu.cdn.example.com`), on the scheme's own port, but not the
domain itself: list that on its own if it is needed. Settings shows it as written. A domain
that is local (`localhost`, or ending `.local`, `.lan`, `.home.arpa` or `.internal`) cannot be
an entry's: each device would be reached without the app asking where it leads. `$server`
follows the server they are signed in to and reaches nothing while they are signed out
(requests still waiting their turn when it changes are checked again). The plugin is not given
the sign-in: a request to the server carries only what the plugin puts in it. A redirect is
followed only to the same scheme, host and port.

A request's `method` is `GET`, `POST`, `PUT`, `PATCH` or `DELETE`, in upper case (an `http`
action with another cannot be read, and is told with `refused`), and its timeout is 1 to 300
seconds, 30 when left out; it is rounded up to 5, 10, 15, 30, 60, 120 or 300. A request is not
sent, but logged and answered `refused`, when:

- it goes to any other host, or its address holds a user name or password, a `#` before its
  path, or is longer than 8192 bytes;
- it has more than 32 headers, a header name of anything but letters, digits and `-`, a
  header that says where it goes or how it is framed and carried (`Host`, `Content-Length`,
  `Transfer-Encoding`, `Connection`, `Upgrade`, `TE`, `Trailer`, `Expect`, `Keep-Alive`, any
  `Proxy-` one), or a header value with a control character other than a tab;
- its body is over 8 MiB, or it has one with `GET` or `DELETE`.

At most 8 requests are out at once, and up to 256 more wait their turn, counting the answers
not yet told; past that a request is refused and not answered. A request is refused too while
the answers not yet told hold more than 32 MiB. A request is answered a quarter of a second
after it was made at the soonest (one refused or failing at once is held until then), and at
most 8 held answers each quarter of a second, so answering each answer with another request
keeps a plugin no busier than a timer would. A request whose body would make those waiting
hold more than 8 MiB is refused. Refusals are logged, at most
120 a minute. The `result` of `http_done` is `ok`, `refused` or `failed`; another kind would
come only with a later plugin API.

An answer's body may be up to 8 MiB: a larger one is let go as it comes, and the request is
answered `failed`.

A host name that leads to this computer or the local network (a loopback, private,
link-local, site-local, shared, unspecified, broadcast or multicast address, or an IPv6
address that stands for an IPv4 one of those: mapped, NAT64 or 6to4) is not reached, and the
request is answered `refused`, unless the user can see from the manifest that it is local:
`$server`, an IP address, `localhost`, or a name without a dot or ending `.local`, `.lan`,
`.home.arpa` or `.internal`. So a plugin that lists `api.example.com` cannot reach a router or
another service on the user's network through it by those addresses. The app knows a local
network only by them: an IPv6 address the network was given from outside (as most home
networks are), or its public IPv4 address, is not recognised as local, so a name that leads
there is reached. A host the user typed for it is reached wherever it leads: the user chose
it, and their own server is often on their own network. A name that cannot be looked up within
10 seconds when it is checked is refused too. The name is looked up again when the request is
sent, so one pointed elsewhere in between (DNS rebinding) is not caught.

A tile's picture is fetched by the app, not the plugin, under the same rule: only from a host
the plugin may reach, and not one on the local network by a name that does not show it. A
redirect is followed, up to 10, to any host the plugin may reach, each checked as the first
is, and never from `https` to `http`: for pictures that `covers.example.com` sends on to
storage hosts whose names change (`ia800204.us.example.org`), list `covers.example.com` and
`*.example.org`. Its address is up to 2048 bytes (a tile with a longer one is refused). It may
be PNG, JPEG or WebP, up to 4 MiB and 2048 pixels a side; it is kept in memory for the session,
and one that cannot be had is not asked for again until the app starts again. The first 120
tiles of a page, and of a Search section, are shown with their pictures; the rest keep their
placeholder.

## Pages

Each page in a running plugin's manifest has an entry in the sidebar, under the plugin's `name`
after the app's own entries (a heading the user can fold them away under), with the icon it
names: `albums`, `bar-chart`, `clock`, `cloud`, `download`, `flame`, `heart`, `link`, `person`,
`playlist`, `radio`, `search`, `sparkle` or `tag` (a note for any other). Back and Forward
return to it like any page, and the plugin hears `page_opened` each time it is opened. Turned
off, or stopped with an error, its entries go, and a page of it on screen gives way to Home.
The user can leave any of them out of the sidebar in Settings > Interface > Sidebar.

A page with `sidebar = false` has no entry: a page for signing in, say, that is opened once. The
plugin's page in Settings > Connections > Plugins has an **Open** button for the first such page,
and the plugin can open any of its pages with `open_page` in answer to a `pressed` or
`submitted` of its own (a Sign in button on its other pages, or in its section of Search), so
that it never takes the screen by itself: at another time, it is refused. It is also left out
when the user is no longer where they pressed (that page, or Search) by the time it comes, or
when it comes more than 10 seconds after the press.

A page with `settings = true` is the plugin's settings: it has no entry in the sidebar, and is
drawn at the end of the plugin's own page in Settings > Connections > Plugins while the plugin
runs, under what the app shows there (its switch, what it asks for, the hosts the user typed for
it). It is opened and drawn as any page is: the plugin hears `page_opened` with its `id` each
time that page in Settings is opened, or when it starts while it is open, and `pressed`,
`submitted` and `toggled` for what is on it. Keep what the user sets there in storage, and show
the page again when it changes. A plugin has one such page at most.

```json
{"actions": [{"type": "open_page", "page": "account"}]}
```

A plugin's page holds what its last `show_page` for it said: a list of nodes, each with a
`kind`, that the app draws with its own widgets, so the page follows the theme and works with
the keyboard and a screen reader like any other. A plugin never brings markup or code into the
window. The page's title is the manifest's; until the plugin shows something, the page says
there is nothing to show yet.

```json
{"type": "show_page", "page": "picks", "children": [
  {"kind": "section", "title": "This week", "note": "From your plays", "children": [
    {"kind": "text", "text": "Three albums for you.", "tone": "dim"},
    {"kind": "tiles", "tiles": [
      {"id": "album:7", "title": "First Light", "line": "Aardvark Quartet", "image": "https://img.example.com/7.jpg"}
    ]},
    {"id": "refresh", "kind": "button", "label": "Refresh", "primary": true}
  ]}
]}
```

| Kind | What |
| --- | --- |
| `section` | A heading (`title`), a line under it (`note`), and its `children` |
| `text` | A paragraph; `tone` is `plain`, `dim` or `attention` (one a later app adds is drawn plain) |
| `button` | A `label`, `primary` for the page's main one; it needs an `id`, which `pressed` reports |
| `row` | A line of a list: a `title`, a quieter `line` under it (in a `tone`), a `status` pill, and up to 4 `buttons` (`id`, `label`) at its right. Rows one after another stand together |
| `field` | A one-line text box: a `label` over it, a `placeholder` while it is empty, and its `value`; `secret` hides what is typed, for a password. It needs an `id`, which `submitted` reports with what it holds when Enter is pressed |
| `switch` | A setting's row: a `label`, a quieter `hint` under it and a switch, `on` or not; it needs an `id`, which `toggled` reports. Switches one after another stand together, as in Settings |
| `notice` | Where the page stands, on its own and centred, for a page that is loading, failed or empty: a `title`, a quieter `text` under it, a `tone`, `busy` for the app's own mark of work under way, and an optional `button` (`id`, `label`) under it, which `pressed` reports |
| `tiles` | Tiles side by side, wrapping, drawn as the app's album tiles: each with a `title`, a quieter `line` under it, an `image` address, `round` for a person, and an `id`, which `pressed` reports, for one that can be pressed. Until its picture has come, or when it cannot be had, a tile shows a placeholder in a colour of its title's. The arrow keys move over them, and Enter presses the one there. Each tile counts as a node |

A field shows its `value` each time the page is drawn: when the plugin shows the page again,
or it is opened again, what was typed gives way to it, so a plugin that wants to keep what was
typed shows it back as the `value`. A switch turns as soon as it is clicked, and stays so
until the plugin shows the page again.

A plugin that signs in to a service of its own asks for the password in a `secret` field, and
keeps what the service gives back (a token, a cookie) rather than the password: what it stores
is a plain file in the data folder, not encrypted, that only the user's account can read. A
secret field is best shown with an empty `value`, and the app writes what is typed in it
nowhere. The plugin should not log it, nor a token: its log lines go into `marquee-player.log`,
and so into what the user pastes from Copy diagnostics.

Text is cut at these lengths, in characters: a section's `title` 120 and `note` 500, a `text`
2000, a button's `label` 60, a row's `title` 200, `line` 500 and `status` 30 and its buttons'
labels 40, a field's and a switch's `label` 120, a field's `placeholder` 120 and `value` 8192,
a switch's `hint` 500, a notice's `title` 120 and `text` 500, a tile's `title` and `line` 200.
A page of more than 2000 nodes or 65,536 characters of `text` nodes, nested more than 8 deep,
with a node of a kind the app does not know, with an ID that is not plain, or with a button,
field or switch without one is not shown, the plugin is told with `refused`, and the page
keeps what it showed.

## Artist pages

A plugin allowed `library` is told each artist page the user opens (`artist_opened`), with its
albums, and may arrange them in sections of its own: up to 16, each with a `title` and the
`id`s of its albums, in order, naming up to 2000 albums in all.

```json
{"type": "arrange_artist", "artist": "n:atomic tides", "sections": [
  {"title": "Albums", "albums": [12, 9]},
  {"title": "Singles and EPs", "albums": [31]}
]}
```

A section's `title` is cut at 60 characters. An album is shown once, in the first section
that names it. The albums no section names stay in the page's own two, **Albums** and
**Appears on**, after the plugin's; an ID that is not one of the page's albums is left out,
so a plugin can neither hide an album nor add one. A section without albums is not shown. The
page is shown at once, then again as the plugin arranges it; opened again, it is shown at once
as last arranged. When two plugins arrange one artist, the
one first in Settings > Connections > Plugins has it. An `arrange_artist` for an artist whose
page was not opened (one the plugin was not told of) is left out.

## Search

A plugin allowed `search` is told what is searched for (`searched`) once typing has stopped
for 600 ms, and may answer with a section of its own under the library's results, headed by
the plugin's name: nodes, as on a page. Only words to look for are told, 2 to 100 characters;
a search with operators (`year:1990s`, `is:favourite`) is a rule for the library and is not,
nor one too short or long, and the plugin is told an empty `query` when the search becomes
one of those or is cleared.

```json
{"type": "show_search", "query": "aardvark", "children": [
  {"kind": "section", "title": "Beyond your library", "children": [
    {"kind": "tiles", "tiles": [{"id": "artist:9", "title": "Aardvark Quartet", "line": "Jazz", "round": true}]}
  ]}
]}
```

The `query` must be the one it was told: an answer that comes after something else is searched
is dropped, and each new search takes the plugins' sections away until they answer it: it is
told again even when it is the one told last (typed on, then back before typing stopped). The
sections follow the library's results, in the order of Settings > Connections > Plugins; a
plugin's answer replaces its last, and one with no `children` takes its section away. A press,
Enter or turn in it comes as `pressed`, `submitted` or `toggled` with the `page` `$search`.

## The queue

A plugin allowed `queue` is told the queue with `queue_changed`: after `started`, and whenever
the queue is replaced or cleared, the track playing from it changes, a track ahead is added or
taken away, the songs `upcoming` names or their order change, or Repeat is turned on or off.
Changes made together (a selection removed, say) are told as one.

```json
{"type": "queue_changed", "queue": 4, "ahead": 2, "repeat": false, "current": {"title": "First Light", "artist": "Aardvark Quartet", "album": "Dawn", "album_artist": "Aardvark Quartet", "duration": 214.0, "library_id": 52, "remote_id": "a1b2"}, "upcoming": ["c3d4", "e5f6"]}
```

- `queue` is a number that changes only when the user replaces the queue (plays an album, say)
  or clears it, not when tracks are added, moved, removed or skipped. It is the same queue only
  while the number is.
- `ahead` is how many tracks come after the current one, in the order they play (shuffled
  too). With `repeat` on (Repeat All or One), the queue starts again rather than run out.
- `current` is the track playing from the queue, as in `track_started`, or `null` when none
  is. It is told with `queue` alone, without `listening`; `paused` and `resumed` still need
  `listening`.
- `upcoming` is the music server's IDs (`remote_id`) of the tracks ahead, in the order they
  play, of the first 100 ahead; a file of the library's own has none and is left out. A plugin
  that keeps the queue going leaves out what is already there.

While a radio station plays nothing is told; once the queue plays again, it is told as it is.

A plugin that keeps the queue going (with songs like the one playing, say) adds to its end with
`queue_add`, by the music server's song IDs, the ones `remote_id` holds:

```json
{"type": "queue_add", "queue": 4, "remote_ids": ["c3d4", "e5f6"]}
```

- The songs the library has are added after the last track, in order (an ID given twice,
  once); they are like any the user added, saved with the queue, and stay when the plugin is
  turned off. The app answers with `queue_added`: how many were `added`, and the IDs the
  library does not have, which are left out (`missing`); none in the library is not an error.
- It never starts playback: a stopped or paused queue stays so, and the songs play only when
  the queue gets to them.
- It is refused, and the plugin told why with `refused`, when `queue` is no longer the
  queue's (the user replaced or cleared it since, so a late answer never lands in an album they
  have just started), while a radio station plays, when nothing in the queue is current, or
  when 100 tracks or more are ahead already.
- One at a time: another before the app has answered the last, or within a second of it, is
  refused. 1 to 50 IDs, each up to 200 characters without control characters.

A plugin may also play songs in place of the queue, from the first, with `queue_play`, as the
user playing a list of them would (a Play button on a mix, or radio from a song the user
picks: play that song, then keep the queue going with `queue_add`):

```json
{"type": "queue_play", "remote_ids": ["a1b2", "c3d4"]}
```

- Only in answer to a `pressed`, `submitted`, `menu_chosen` or `songs_chosen` of its own, as
  `open_page`, so it never starts playback by itself; in any other reply it is refused, and so
  it is when it comes more than 10 seconds after the press.
- The songs the library has replace the queue and the first plays (under Shuffle, the rest
  are shuffled); a radio station playing ends. With none in the library, the queue is not
  touched. The app answers with `queue_added`, its `queue` the one that then plays, and then
  tells `queue_changed` as for any queue replaced. 1 to 50 IDs, as for `queue_add`.

In Rust, `marquee_plugin::queue_add(queue, ids)` and `queue_play(ids)` make the actions, and
`MAX_QUEUE_ADD` and `MAX_AHEAD` are the limits.

## Controls

A plugin may add to the app's own places what its manifest's `[[controls]]` list, each with an
`id` (unique among its controls), a `label` and a `place`. They show only while the plugin
runs, and its row in Settings says what it adds. With no plugin, the app looks as it always
does.

- `place = "song"`: an entry in the menu of a song, in any list of songs and in the queue,
  after the app's own entries, under a heading with the plugin's name. Two at most. Choosing it
  sends `menu_chosen` with the entry's `id` and the song as `track_started` has it:

  ```json
  {"type": "menu_chosen", "id": "radio", "track": {"title": "First Light", "artist": "Aardvark Quartet", "album": "Dawn", "album_artist": "Aardvark Quartet", "duration": 214.0, "library_id": 52, "remote_id": "a1b2"}}
  ```

  It is told only to the plugin whose entry it is, and needs no permission: the user chose to
  give it that song. It is a press of the user's, so its reply may `open_page` and, with
  `queue`, `queue_play` (radio from that song: play it, then keep the queue going with
  `queue_add`).

- `place = "album"`, `"artist"` or `"playlist"`: an entry in the menu of an album (on its tile
  and its page), of an artist (its picture on Artists, which has a menu only for plugins'
  entries) or of a playlist (in the sidebar and on Playlists), as a song's: two at most of
  each. Choosing it sends `songs_chosen` with the entry's `id`, the `place`, the `name`, the
  music server's `remote_id` of an album it has (an artist or a playlist has none), and its
  `tracks` as `track_started` has them, the first 100 (`MAX_CHOSEN`): an album's and a
  playlist's in order, a smart playlist's worked out by its rules first, an artist's most
  played first:

  ```json
  {"type": "songs_chosen", "id": "radio", "place": "album", "name": "Dawn", "remote_id": "al1", "tracks": [{"title": "First Light", "artist": "Aardvark Quartet", "album": "Dawn", "album_artist": "Aardvark Quartet", "duration": 214.0, "library_id": 52, "remote_id": "a1b2"}]}
  ```

  Told and allowed as `menu_chosen` is.

- `place = "queue"`: a button in the queue panel's header, before the app's own, with the
  `icon` named (as a page's is) and its `label` after the plugin's name as its tooltip. One a
  plugin, and two in all (the first plugins'). Pressing it sends `pressed` with the `page`
  `$queue` and its `id`, a press like any: its reply may `open_page` or `queue_play`. The plugin
  may show it on, as a switch is, with `set_control` (`{"type": "set_control", "id": "keep",
  "on": true}`), and off again; it starts off.
- `place = "player"`: a button on the player bar, before Sound, as the queue's is: one a
  plugin, two in all; a press is `pressed` with the `page` `$player`. The bar has little room,
  so keep it for what is used while listening (radio for the song playing, say).

A `place` this app does not know (one of a later app's) is left out, and named in the log as an
unknown key is.

## Updates

With **Check for plugin updates** on, the app asks GitHub once a day for the latest release of
the repository a plugin's `[update]` names (once the user has turned the plugin on), and
offers it when its tag is a later version than the installed `version` (`v1.2.0` or `1.2.0`;
versions are compared as numbers, so `1.10` comes after `1.9`, and one that is not 1 to 4
plain numbers is never offered an update). Drafts and pre-releases are not offered. The user
installs it with **Update**.

A release holds `plugin.toml`, the module it names, and a signature of each from minisign, as
assets of the release:

```sh
minisign -G                     # once: the key pair; its .pub file's second line is `key`
minisign -S -t "now-playing-file 1.2.0" -m plugin.toml plugin.wasm
```

The trusted comment (`-t`) must be the plugin's ID and the version, as written here, so that a
file signed for one release cannot be passed off as another's. minisign names each signature
after its file: `plugin.wasm.minisig2` with minisign 2's default key, `plugin.wasm.minisig` with
an Ed25519 one (`minisign -G -E`); upload them under those names.

The update is taken only when both files are signed with the key the *installed* manifest names,
the new `plugin.toml` has the same `id`, the tag's version as its `version`, and the same
`[update]`. To change the key or the repository, users install the plugin again by hand. The
release's files replace the plugin's folder as a whole; what the plugin stored is kept.

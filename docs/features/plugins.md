# Plugins

A plugin adds something Marquee Player does not do itself: a page of suggestions, a list to
work through, another way of arranging an artist's albums. Someone else writes it, and you
choose whether it runs. One copy works on Windows, Linux and macOS; the Android app does not
run plugins.

Open **Settings > Connections > Plugins**. **Installed plugins** lists each plugin in the
plugins folder with what it asks for and its switch. Nothing runs until you turn its switch
on, and turning it off stops it at once. Click a plugin (or its **Open**) for its own page:
its version, its author and what it says it does, its switch again, and what you set for it,
such as the hosts you type for it and its update. While it runs, a plugin can add settings of
its own at the end of that page. **Plugins** at the top of that page goes back to the list. You
can also search Settings for `plugins`.

## Plugins that come with Marquee Player

Some plugins come with the app, so they are there whether or not the plugins folder holds any.
They are listed first, off until you turn them on, as any plugin is; their row says they come
with Marquee Player. Each is updated with the app, never on its own, and cannot be removed,
only turned off. A plugin in the plugins folder with the ID of one of them is left out.

- **Release sections** puts an artist's own albums in sections by their release type, as
  MusicBrainz names it (the `RELEASETYPE` tag MusicBrainz Picard writes, or what your music
  server says): **Albums**, then **EPs**, **Singles**, **Live albums**, **Compilations**,
  **Soundtracks**, **Remixes** and **Demos**, each shown only when it has albums. A live EP is
  a live album, and a compilation is one whatever else it is; an album of no known type stays
  under Albums, and those the artist appears on in **Appears on**. On its page in Settings,
  each kind can be switched off, so that its albums stay under Albums, and singles and EPs can
  share one section. The titles are in the app's language. It asks only to read your library.

## Install or remove a plugin

1. Choose **Open plugins folder**.
2. Copy the plugin's folder into it. Each plugin is one folder, named as the plugin's ID,
   holding its `plugin.toml` and its module (`plugin.wasm`). Extract archives first.
3. Start Marquee Player again. The plugin is listed, turned off.
4. Read what it asks for, then turn its switch on.

To update a plugin by hand, replace the files in its folder and start the app again; one that
says where its updates are published can also be updated from Settings ([below](#updates)).
To uninstall it, turn it off and delete its folder; a plugin whose folder is gone is no longer
allowed once the app starts again, so one put there later under its ID starts turned off. What
it stored stays in `plugin-data/<id>.json` in the data folder
([where](../architecture.md#files)) until you delete that too.

### Folder locations

The folder sits beside `settings.json` and the themes folder. The button opens the right one
even when the app is running from a portable drive.

| Edition | Plugins folder |
| --- | --- |
| Windows | `%APPDATA%\MarqueePlayer\plugins\` |
| Windows portable | `Data\plugins\` beside the executable |
| Linux, including a regular AppImage | `$XDG_CONFIG_HOME/marquee-player/plugins/` or `~/.config/marquee-player/plugins/` when unset or relative |
| Portable Linux AppImage | `<name>.AppImage.home/.config/marquee-player/plugins/` beside the AppImage. A sibling `<name>.AppImage.config/` takes precedence for configuration, giving `<name>.AppImage.config/marquee-player/plugins/` |
| macOS | `~/Library/Application Support/MarqueePlayer/plugins/` |
| Any edition with `MP_DATA_DIR` set | `<MP_DATA_DIR>/plugins/` takes precedence over all other locations |

## What a plugin may do

Every plugin can show its own pages, keep a little data of its own (up to 8 MiB), set timers
and show a short message at the bottom of the window, after its name. Anything more it must
ask for, and its row says what:

- **Reaches** a list of hosts: it may send requests to those, and show pictures from them,
  and to no others. One written `*.archive.org` stands for every host under archive.org
  (`ia800204.us.archive.org`, say), as many as its owner makes. A host that leads into your
  own network (your router, another computer) is reached only when the list shows it is
  local: an address, `localhost`, a name without a dot or ending `.local`, `.lan`, `.home.arpa`
  or `.internal`, or the server you are signed in to when the list has it. (Your network's
  public addresses, IPv6 ones included, are not known as yours: see
  [Writing a plugin](../writing-plugins.md#network).) **The server you are signed in to** means
  your music server, whichever it is; the plugin is not given your sign-in.
- **Is told what you play**: each track as it starts, when it counts as a play, and when you
  pause or go on. Never a radio station.
- **Reads your library**: it is told the albums of each artist page you open, and may arrange
  them in sections of its own (below).
- **Is told what you search for**: what you type in Search, once you stop typing (never a
  search with operators such as `year:`), so it can add a section of its own, under its
  name, below your library's results, such as artists you don't have yet.
- **Is told what plays from your queue and what comes next, adds songs to its end, and plays
  songs when you press its buttons**: the track playing from the queue, how many tracks come
  after it and which of them are from your music server, and whether Repeat is on, whenever
  that changes; and it may add songs your library has to the end of the queue, such as ones
  like the song playing, so it learns which of those your library has. Adding never starts
  playback, never touches a queue you have replaced since, and never happens while a radio
  station plays. What it added is like anything you add: remove it as you would. When you
  press a button on its page or its section of Search (**Play** on a mix, say), it may play
  songs in place of your queue, as playing an album does; it can never do that by itself.
- **Reaches the hosts you type for it**: once it is on, its page has a field (the plugin names
  it: **Your server's address**, say). Type a host there, with its port if it needs one
  (`music.example.net:4533`), and choose **Allow**; it may then reach that host too, even one
  on your own network. **Remove** takes one away. Up to 4; they are kept when the plugin is
  updated, and the plugin starts again whenever they change.

Turning a plugin on allows all it asks for. If an update asks for more, it stays off, and its
row says so until you turn it on again.

A plugin may also add to the app's own places, and its row says what (**Adds "Start radio" to
the menus of songs**, say). While it runs, the menus of songs (in any list, and in the queue),
albums, artists (right-click a picture on Artists) and playlists have its entries at the end,
under its name, and the queue panel's header and the player bar (before Sound) may have its
button; hold the pointer over one to see whose it is. Choosing an entry gives the plugin that
song, or the name and songs of what it was chosen for; entries and buttons count as a press of
one of its buttons.

Whatever it was allowed, a plugin runs apart from the app, with limits on its time and
memory. It cannot read your music files, your settings, your sign-ins and keys, or what another
plugin stores, and one that goes wrong is stopped without taking the app with it.

## A plugin's pages

A plugin's pages have entries in the sidebar under the plugin's name, after the app's own: a
click on the name (or Enter or Space on it) folds them away, and again brings them back. Back
and Forward return to them like any page. Settings > Interface > Sidebar lists them with the
app's own, so you can leave any of them out. With no plugin running, the sidebar is as it
always was. A plugin can keep a page out of the sidebar itself, one for signing in say:
**Open** on its page in Settings > Connections > Plugins opens it, and so can a button on its
other pages. The app draws them with its own lists, buttons, switches and tiles, so they
follow your theme and work with the keyboard and a screen reader. Their words are the
plugin's own: it is told the language you chose, and writes in it if it can. A tile's picture
comes only from a host the plugin may reach, and is followed only to another of those when it
is sent on; until it has come, or when it cannot be had, the tile shows a coloured
placeholder, as an album without a cover does.

## Artist pages

A plugin that reads your library may arrange an artist's albums in sections of its own, such as
Singles and EPs or Live, before the page's own **Albums** and **Appears on**. It can only
arrange what is there: an album it leaves out stays in the page's own sections, and it cannot
add one. When two plugins arrange the same artist, the first in the list has it. Turn the
plugin off and the page is as the app arranges it again.

## Updates

A plugin's author can publish its updates on GitHub, signed with a key of theirs that the
plugin's `plugin.toml` names. Turn on **Check for plugin updates** (off unless you turn it on)
and Marquee Player asks GitHub once a day whether such a plugin you turned on has a newer
version; it asks at once when you turn it on, and at the next start after a day.

1. A newer version shows on the plugin's row and on its page: **Version 1.2.0 is out**.
2. Choose **Update** on its page. The app downloads it and installs it only if every file is
   signed with the key the installed plugin names, for that plugin and that version. Otherwise
   nothing changes, and the log says why.
3. The plugin starts again as the new version. If the new version asks for more than you
   allowed, it stays off until you turn it on to allow that too.

Nothing is installed without your click. The plugin's folder is replaced as a whole by what the
release holds; what the plugin stored, in `plugin-data`, is kept.

## What is sent where

- A plugin's requests and its tiles' pictures go only to the hosts you allowed it. Requests
  carry what the plugin puts in them; the app adds only its name (`MarqueePlayer/<version>`).
- A plugin that is told what you play, reads your library, is told what you search for or what
  plays from your queue may send that to the hosts you allowed it. Allow those only to a
  plugin you trust with them.
- With **Check for plugin updates** on, GitHub (api.github.com) is asked once a day for the
  latest release of each plugin you turned on that names where its updates are published,
  with the app's name and version and nothing else. **Update** downloads that release from
  github.com.
- `settings.json` keeps what you allowed each plugin, by its ID. What a plugin stores is in
  `plugin-data/<id>.json` in the data folder; a tile's pictures are kept in memory only.

## When something goes wrong

| What happens | What to do |
| --- | --- |
| A plugin copied into the folder is not listed | Its folder must be named as its ID and hold a `plugin.toml` that reads, and the module it names; a link (or alias) to a folder elsewhere is not taken, so copy the folder itself. The log (`marquee-player.log`) says why one was left out, on a line starting `plugins:` |
| **It asks for more than you allowed** | It was updated to ask for more. Read what it asks for now, and turn it on to allow that too |
| **It stopped with an error** | The log says why, on lines starting `plugin <id>`. Turn it off and on to start it again; if it stops again, tell its author |
| **Update** does nothing but say the plugin was not updated | The log says why, on lines starting `plugin <id>`: most often a file of the release that is not signed with the key the installed plugin names, or a release that is not there. Tell its author |
| What it stored does not read | It is kept as `plugin-data/<id>.json.bad`, and the plugin starts with nothing stored; if it cannot be kept so, or cannot be opened at all, it is not written over until the app starts again |
| A plugin does something you did not expect with what you allowed it | Turn it off, and tell its author |
| A plugin reaches past what you allowed it | That is a security problem in Marquee Player: please report it as [SECURITY.md](../../SECURITY.md) says |

## Write a plugin

Plugins are WebAssembly modules, written in any language that builds one; Rust has a crate and
an example to start from. See [Writing a plugin](../writing-plugins.md).

# Security

## Reporting a vulnerability

Please do not open a public issue for a security problem. Report it privately through GitHub:
the repository's **Security** tab, **Report a vulnerability** (GitHub's private vulnerability
reporting). Say what is affected (the desktop app or the Android client, and the version that
Settings > About shows), how to reproduce it, and what it lets someone do.

You get an answer once the report has been read. A fix goes into the next release, and the
advisory is published with it, crediting you unless you would rather not be named.

## What counts

The apps handle things that must stay private: a Navidrome server's address, user name and
token, the Plex token, the Last.fm and ListenBrainz keys, and the user's music files, which
only the tag editor may write. The app adds and deletes files in a music folder only for albums
the user downloads from a server, and deletes only what it downloaded. The tokens and keys are
encrypted on disk on Windows (DPAPI) and Android (a Keystore key); on Linux and macOS they are in files only their user can read (mode
0600). A way to read those secrets, to get them into a log or Copy
diagnostics, to make the app write to music files without tag editing turned on, to make it
delete a music file it did not download, or to make it reach the network for a service the user
has not set up is a vulnerability. So is a file (a track, a playlist, a cover, a theme or a preset) that makes
the app run code or write outside its own folders and the chosen download folder.

A plugin is code, but it runs only once the user has turned it on in Settings, and then only
inside the app's sandbox ([docs/features/plugins.md](docs/features/plugins.md)). A way for a
plugin to run before it is turned on, to keep running once it is turned off, or to reach past
what it was allowed is a vulnerability: to reach a host it was not granted (one its manifest
lists that the user allowed, or one the user typed for it in Settings), to see what plays,
the library, the queue or what is searched for without being allowed to, to add to the queue
or play songs without being allowed to, to start playback other than in answer to the user's
press or Enter on one of its pages or its section of Search, press of one of its buttons in the
queue panel or on the player bar, or choice of one of its entries in a menu (within 10 seconds
of it), to change the queue other than by adding to its end or playing songs in its place at
such a press, to read the secrets above or another plugin's data, to touch files outside its
own storage, to open one of its pages other than in answer to such a press, to show anything
in the app's own places other than what its manifest lists, under its name, or to stop the app
rather than itself. A plugin that misuses what the user allowed it (sending what plays to the
host it was granted, say) is not; report it to its author. A way to have an update installed
that the key in the installed plugin's `plugin.toml` did not sign for that plugin and version
([docs/writing-plugins.md](docs/writing-plugins.md#updates)), or installed without the user
choosing Update, is a vulnerability too. Two things that reach the local network are not: a
manifest's host name pointed there after the app looked it up (DNS rebinding), since the app
refuses a name that leads there when it checks but not a change in between, nor a name that
leads to the network's own public IPv4 or IPv6 addresses, which it does not know as local;
and a host the
user typed for a plugin, which is reached wherever it leads
([docs/writing-plugins.md](docs/writing-plugins.md#network)).

Only the latest release is supported.

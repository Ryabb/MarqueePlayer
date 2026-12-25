# When something goes wrong

What the app does when the machine, the library or its own files misbehave. Each case is
covered by a test, a fuzz test or a bench scenario ([The bench runner](testing.md#the-bench-runner)).

| What happens | What the app does |
| --- | --- |
| A crash | A message says what happened, that the library and settings are kept, and where the log is; then the app closes. Never a silent exit or a frozen window |
| Reporting a problem | Settings > About > **Copy diagnostics**: the version, the sound device, the library's size, the settings that change what plays and the end of the last two logs, with your user name and home folder taken out |
| The log | `marquee-player.log` starts afresh at each start; the previous run's is kept as `marquee-player.previous.log` |
| No window can open, the data folder is read-only, the library is held by another program or the disk is full | It says why at start and what to do |
| The library database is damaged | It offers to restore the newest backup that is whole, or a new library, and keeps the damaged file as `library.damaged-<time>.db` ([Backups of the library](#backups-of-the-library)) |
| The library is from a newer version | It refuses to open it and names the backup copy kept at the last update |
| An update of the library is interrupted | Nothing is lost; it goes on at the next start |
| `settings.json` is damaged | Only the bad settings reset (the pill names them); the old file is kept as `settings.json.bad`. `lastfm.json`, `scrobbles.json` and `navidrome.json` the same (a damaged `navidrome.json` starts signed out) |
| `downloads.json` (the files downloaded from a server) is damaged | It is kept as `downloads.json.bad` (then `.2.bad`, ...) and a new one begun. The albums stay and play, but **Remove download** no longer knows their files: delete them yourself, or quit the app, repair the kept file and put it back as `downloads.json`. One that cannot be read is left alone, and nothing is downloaded or removed until it can be |
| A [theme](features/theming.md#live-reload-and-troubleshooting) is damaged or missing | A bad save keeps the last good version. At startup a missing bundled copy is recreated and a broken one uses its original colours. Existing files are left alone |
| A [plugin](features/plugins.md#when-something-goes-wrong) fails to load, stops with an error or is updated to ask for more | Only that plugin stops; its row in Settings > Connections > Plugins says so and the log says why. What it stored, if damaged, is kept as `plugin-data/<id>.json.bad` |
| A change cannot be written (disk full, database held) | The pill says so; a counted play is kept and written later |
| A damaged audio file | It is reported as damaged and the queue moves on; a track cut short says "stopped early" |
| A server track's download fails | It is retried after 0.5, 1, 2, 4 and 8 s, then the pill says why and the queue moves on; two failures in a row stop playback (see [Streaming](features/navidrome.md#streaming)) |
| No sound device | The pill and Settings > Playback say so; it retries and plays once a device is back |
| Quitting with unsaved tag edits | The window comes back asking about them (Windows shutting down still closes at once) |
| A list changes under an open menu | The menu acts on the item it was opened on, or says it is gone |

## Backups of the library

Beside `library.db` ([where](architecture.md#files)); `<time>` is in Unix seconds:

| File | What it is | Kept |
| --- | --- | --- |
| `library.backup-<time>.db` | A copy of the library, made in the background once a day while the app runs | The newest 3 |
| `library.v<n>.bak.db` | The library as it was before an update changed its format | Until you delete it |
| `library.damaged-<time>.db` (and its `-wal`) | A damaged library, set aside when a backup was restored or a new library started | Until you delete it |
| `library.previous-<time>.db` | The daily copies of a library that was replaced by a new one | Until you delete it |

Each copy is one whole file, written under a `.partial` name and checked before it gets its
name. A copy that cannot be made or does not pass its check removes none of the older ones, and
a library found damaged is not copied.

When the library is damaged, the app asks at start. **Yes** restores the newest copy that passes
its check: plays, favourites and playlists changed since that day are lost, pending server plays
and favourite changes from the older copy are cleared so they are not re-sent, and the music
folders are read again. **No** starts a new library. **Cancel** closes the app and leaves
everything as it is.

By hand: quit the app, move `library.db`, `library.db-wal` and `library.db-shm` out of the folder,
copy the file to go back to as `library.db`, and start the app.

# Plugins

A plugin adds to Marquee Player without changing it. It is a WebAssembly module with a
`plugin.toml` beside it, and one copy works on Windows, Linux and macOS.

> Work in progress: this describes the plugin API as it is being built. The app does not yet
> load plugins.

## The manifest

`plugin.toml` says who the plugin is and what it asks to be allowed:

```toml
[plugin]
id = "now-playing-file"      # a-z, 0-9 and -, 3 to 48; also its folder's name
name = "Now playing to a file"
version = "1.0.0"
api = 1                      # the plugin API it was written for
author = "Someone"
description = "Writes the playing track to a text file."
entry = "plugin.wasm"        # the module, beside plugin.toml (this is the default)

[permissions]
network = ["api.example.com", "music.example:4600", "$server"]
```

- `network` lists host names, with a port when it is not the scheme's own. `$server` means
  whichever music server you are signed in to. Requests go nowhere else.
- A manifest larger than 64 KiB, an `api` newer than the app speaks, or an ID, entry or host
  that is not plain is refused, and the reason is given. Keys the app does not know are
  listed in the log and otherwise left alone, so a plugin written for a later version still
  loads where it can.

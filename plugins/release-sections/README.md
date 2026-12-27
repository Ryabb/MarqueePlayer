# Release sections

A plugin that comes with Marquee Player: it puts an artist's own albums in sections by their
release type, as MusicBrainz names it (the `RELEASETYPE` tag MusicBrainz Picard writes, or what
the music server says). Turn it on in Settings > Connections > Plugins; it asks only to read
your library ("Reads your library"), reaches no host and keeps only its settings.

- **Albums**: a type of `album`, any type not below, or none.
- **EPs** and **Singles**: a primary type of `ep` or `single`.
- **Live albums**, **Compilations**, **Soundtracks**, **Remixes** and **Demos**: a secondary
  type of `live`, `compilation`, `soundtrack`, `remix` or `demo`. These come before the
  primary type, so a live EP is a live album, and a compilation is one whatever else it is.

The albums the artist appears on stay in the page's own **Appears on**. An empty section is left
out. The section titles are in the app's language.

On its page in Settings (click it in the list), each kind can be switched off, so that its
albums stay under Albums, and singles and EPs can share one section.

## Build

The app takes in `plugin.wasm` from this folder when it is built
(`crates/app/src/plugins/bundled.rs`), so a change here is built into it again with

```sh
rustup target add wasm32-unknown-unknown   # once
cargo xtask plugins
```

which writes `plugin.wasm` the same way on every machine (no paths of the machine in it).
`cargo xtask check` runs the tests below and, where the target is installed, checks that
`plugin.wasm` is what the source builds. The logic can be tried without the module, as a plain
`cargo test` here runs on the SDK's stand-ins for the app.

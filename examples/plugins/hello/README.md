# Hello: an example plugin

A Marquee Player plugin written in Rust with the plugin SDK (`crates/plugin-sdk`; see
[Writing a plugin in Rust](../../../docs/features/plugins.md#writing-a-plugin-in-rust)). It adds
a page, Hello, to the sidebar, with a button that counts its presses; the count is kept in the
plugin's storage and each press shows a message at the bottom of the window.

It is a crate of its own, outside the app's workspace, so `cargo xtask check` never builds it.

## Build

```sh
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
```

The module is `target/wasm32-unknown-unknown/release/hello.wasm`. Its logic can be tried
without it, as a plain `cargo test` runs on the SDK's stand-ins for the app.

## Install

Make a folder named as the plugin's ID, `hello`, in the plugins folder (see
[Installing a plugin](../../../docs/features/plugins.md#installing-a-plugin) for where it is),
and copy `plugin.toml` and the module, renamed `plugin.wasm`, into it (`$PLUGINS` being the
plugins folder):

```sh
mkdir -p "$PLUGINS/hello"
cp plugin.toml "$PLUGINS/hello/"
cp target/wasm32-unknown-unknown/release/hello.wasm "$PLUGINS/hello/plugin.wasm"
```

Start Marquee Player again, then turn the plugin on in Settings > Connections > Plugins.

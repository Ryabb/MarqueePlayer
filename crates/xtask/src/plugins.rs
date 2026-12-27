//! `cargo xtask plugins`: the plugins that come with the app (`plugins/<name>`, each a crate of
//! its own, outside the workspace), built for wasm32 into their folder's `plugin.wasm`, which the
//! app takes in (crates/app/src/plugins/bundled.rs). `--check` checks that each `plugin.wasm` is
//! what its source builds; `cargo xtask check` runs that where the wasm32 target is installed,
//! and each plugin's clippy and tests everywhere.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::args::{COMMON_HELP, Common, Parser};
use crate::cmd;
use crate::report::{self, Fail};
use crate::workspace::Workspace;

const WASM: &str = "wasm32-unknown-unknown";

fn help() -> String {
    format!(
        "\
cargo xtask plugins [--check] [options]

The plugins that come with the app (plugins/<name>, each a crate of its own): each built for
{WASM} on its release profile, with its Cargo.lock, into plugins/<name>/plugin.wasm, which the
app takes in when it is built. The checkout's folder and cargo's home are written into the
module as /repo and /cargo, so it is the same on every machine with the same toolchain.
Needs the target (`rustup target add {WASM}`). Builds in <target folder>/plugins.

Options:
  --check            build each into the target folder instead, and fail unless it is the
                     plugin.wasm in its folder (cargo xtask check runs this where the target
                     is installed)
{COMMON_HELP}"
    )
}

pub fn run(args: Vec<String>) -> Result<(), Fail> {
    let mut p = Parser::new("plugins", args);
    let mut common = Common::default();
    let mut check = false;
    while let Some(a) = p.next()? {
        match a.as_str() {
            "-h" | "--help" => {
                println!("{}", help());
                return Ok(());
            }
            "--check" => check = true,
            _ if common.take(&a, &mut p)? => {}
            _ => return Err(p.unknown(&a)),
        }
    }
    let ws = Workspace::find(&common)?;
    if !wasm_target(&ws.root) {
        return Err(Fail::msg(format!("the {WASM} target is not installed: rustup target add {WASM}")));
    }
    for dir in bundled(&ws.root) {
        let name = name(&dir);
        if check {
            report::step(&format!("plugins/{name}/plugin.wasm is what its source builds"), || same(&ws, &dir))?;
        } else {
            report::step(&format!("build plugins/{name}/plugin.wasm"), || {
                let module = std::fs::read(build(&ws, &dir)?).map_err(|e| Fail::msg(format!("the module built: {e}")))?;
                std::fs::write(dir.join("plugin.wasm"), module).map_err(|e| Fail::msg(format!("plugins/{name}/plugin.wasm: {e}")))?;
                Ok(0)
            })?;
        }
    }
    Ok(())
}

/// The folders of the plugins that come with the app, by name.
pub fn bundled(root: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root.join("plugins")).into_iter().flatten().flatten().map(|e| e.path()).filter(|d| d.join("Cargo.toml").is_file()).collect();
    dirs.sort();
    dirs
}

pub fn name(dir: &Path) -> String {
    dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Whether the toolchain the checkout builds with has the wasm32 target.
pub fn wasm_target(root: &Path) -> bool {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let out = cmd::output(Command::new(rustc).current_dir(root).args(["--print", "sysroot"]));
    out.is_ok_and(|o| o.status.success() && Path::new(String::from_utf8_lossy(&o.stdout).trim()).join("lib/rustlib").join(WASM).is_dir())
}

/// Cargo run in a plugin's folder, building in <target folder>/plugins.
pub fn cargo(ws: &Workspace, dir: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(cmd::cargo_program());
    c.current_dir(dir).env("CARGO_TARGET_DIR", ws.target.join("plugins")).args(args);
    c
}

/// Its module built for wasm32, without the machine's paths in it: the path of the module made.
fn build(ws: &Workspace, dir: &Path) -> Result<PathBuf, Fail> {
    let home = std::env::var_os("CARGO_HOME").map(PathBuf::from).or_else(|| std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(|h| PathBuf::from(h).join(".cargo")));
    let mut flags = Vec::new();
    if let Some(home) = home {
        flags.push(remap(&home, "/cargo"));
    }
    flags.push(remap(&ws.root, "/repo"));
    // One flag a field, so a folder with a space in its name stays one.
    let mut encoded = OsString::new();
    for (i, f) in flags.iter().enumerate() {
        if i > 0 {
            encoded.push("\u{1f}");
        }
        encoded.push(f);
    }
    let mut c = cargo(ws, dir, &["build", "--release", "--locked", "--target", WASM]);
    let code = cmd::status(c.env_remove("RUSTFLAGS").env("CARGO_ENCODED_RUSTFLAGS", encoded))?;
    if code != 0 {
        return Err(Fail::code(code));
    }
    Ok(ws.target.join("plugins").join(WASM).join("release").join(format!("{}.wasm", name(dir).replace('-', "_"))))
}

fn remap(from: &Path, to: &str) -> OsString {
    let mut f = OsString::from("--remap-path-prefix=");
    f.push(from);
    f.push("=");
    f.push(to);
    f
}

/// 0 when each plugin's plugin.wasm is what its source builds.
pub fn verify(ws: &Workspace) -> Result<i32, Fail> {
    for dir in bundled(&ws.root) {
        let code = same(ws, &dir)?;
        if code != 0 {
            return Ok(code);
        }
    }
    Ok(0)
}

/// 0 when the module its source builds is its folder's plugin.wasm.
fn same(ws: &Workspace, dir: &Path) -> Result<i32, Fail> {
    let built = std::fs::read(build(ws, dir)?).map_err(|e| Fail::msg(format!("the module built: {e}")))?;
    let kept = std::fs::read(dir.join("plugin.wasm")).unwrap_or_default();
    if built == kept {
        return Ok(0);
    }
    println!("plugins/{}/plugin.wasm is not what its source builds: run `cargo xtask plugins` and commit it", name(dir));
    Ok(1)
}

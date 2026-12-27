use super::*;

// The files of `fixtures/`: bench-updating 1.1.0's release, signed with throwaway keys (the
// secret halves were not kept) by `minisign -S -t "bench-updating 1.1.0" -m ...`.
// `rekeyed.toml` is the same manifest naming another key, signed with the first.
const KEY: &str = "U0xPSHB+d/lt/KcIsViEetfmI3xsodKPwk2Wm4r/8stgR1hCEpg9zkUz";
const ED25519_KEY: &str = "RWS3TAmSPWhWszrIaLaSSFDokObQrRCHcHFpAufcYTIs7xp70THJWXxC";
const TOML: &[u8] = include_bytes!("fixtures/plugin.toml");
const TOML_SIG: &[u8] = include_bytes!("fixtures/plugin.toml.minisig2");
const WASM: &[u8] = include_bytes!("fixtures/plugin.wasm");
const WASM_SIG: &[u8] = include_bytes!("fixtures/plugin.wasm.minisig2");
const WASM_ED25519_SIG: &[u8] = include_bytes!("fixtures/plugin.wasm.minisig");
const REKEYED: &[u8] = include_bytes!("fixtures/rekeyed.toml");
const REKEYED_SIG: &[u8] = include_bytes!("fixtures/rekeyed.toml.minisig2");

fn installed(key: &str) -> Manifest {
    Manifest::parse(&format!("[plugin]\nid = \"bench-updating\"\nname = \"N\"\nversion = \"1.0\"\napi = 1\n[update]\nrepository = \"bench/updating\"\nkey = \"{key}\"")).unwrap()
}

/// A release of these files, by name.
fn release(files: &[(&str, &[u8])]) -> impl Fn(&str, usize) -> Result<Vec<u8>, String> {
    let files: Vec<(String, Vec<u8>)> = files.iter().map(|(n, b)| (n.to_string(), b.to_vec())).collect();
    move |name, max| match files.iter().find(|(n, _)| n == name) {
        Some((_, b)) if b.len() <= max => Ok(b.clone()),
        Some(_) => Err(format!("{name} too large")),
        None => Err(format!("{name}: the answer was 404")),
    }
}

fn good() -> Vec<(&'static str, &'static [u8])> {
    vec![("plugin.toml", TOML), ("plugin.toml.minisig2", TOML_SIG), ("plugin.wasm", WASM), ("plugin.wasm.minisig2", WASM_SIG)]
}

#[test]
fn versions_compare_as_numbers() {
    assert_eq!(numbers("v1.2.0"), Some(vec![1, 2, 0]));
    assert!(later(&numbers("1.10").unwrap(), &numbers("1.9").unwrap()));
    assert!(later(&numbers("1.0.1").unwrap(), &numbers("1").unwrap()));
    assert!(!later(&numbers("1.0.0").unwrap(), &numbers("1").unwrap()));
    assert!(is_later("v1.1", "1.0") && !is_later("v1.0", "1.0") && !is_later("v2", "1.0-beta"));
    for v in ["", "1.0-beta", "1..2", "1.2.3.4.5", "+1", "next"] {
        assert_eq!(numbers(v), None, "{v}");
    }
}

#[test]
fn only_a_later_published_release_is_offered() {
    let answer = |tag: &str, rest: &str| format!("{{\"tag_name\": \"{tag}\"{rest}}}");
    assert_eq!(newer(200, &answer("v1.1.0", ""), "1.0"), Some("v1.1.0".into()));
    assert_eq!(newer(200, &answer("1.0.0", ""), "1.0"), None, "the same");
    assert_eq!(newer(200, &answer("v0.9", ""), "1.0"), None, "older");
    assert_eq!(newer(200, &answer("v2", ", \"prerelease\": true"), "1.0"), None);
    assert_eq!(newer(200, &answer("v2", ", \"draft\": true"), "1.0"), None);
    assert_eq!(newer(200, &answer("latest", ""), "1.0"), None, "a tag that is not a version");
    assert_eq!(newer(200, &answer("v2", ""), "1.0-beta"), None, "an installed version that is not plain numbers");
    assert_eq!(newer(404, "", "1.0"), None);
}

#[test]
fn an_update_signed_with_the_installed_key_is_taken() {
    let (toml, entry, wasm) = signed_update(&installed(KEY), "v1.1.0", release(&good())).unwrap();
    assert_eq!((toml.as_slice(), entry.as_str(), wasm.as_slice()), (TOML, "plugin.wasm", WASM));
    assert_eq!(signed_by(ED25519_KEY, "plugin.wasm", WASM, WASM_ED25519_SIG, "bench-updating 1.1.0"), Ok(()), "an Ed25519 key's");
}

#[test]
fn an_update_not_signed_so_is_refused() {
    let with = |name: &str, bytes: &'static [u8]| {
        let mut files = good();
        files.iter_mut().find(|f| f.0 == name).unwrap().1 = bytes;
        signed_update(&installed(KEY), "v1.1.0", release(&files)).unwrap_err()
    };
    let mut changed = WASM.to_vec();
    changed[WASM.len() - 1] ^= 1;
    let changed: &'static [u8] = changed.leak();
    assert!(with("plugin.wasm", changed).contains("plugin.wasm is not signed with the key"));
    assert!(with("plugin.wasm.minisig2", TOML_SIG).contains("not signed"), "another file's signature");
    assert!(with("plugin.toml.minisig2", b"untrusted comment: x\nnot a signature").contains("does not read"));
    let why = signed_update(&installed(KEY), "v1.2.0", release(&good())).unwrap_err();
    assert!(why.contains("signed for \"bench-updating 1.1.0\""), "an older release's files as a later one's: {why}");
    let other = signed_update(&installed(&"U0xP".repeat(14)), "v1.1.0", release(&good())).unwrap_err();
    assert!(other.contains("key"), "another key: {other}");
    let ed = signed_update(&installed(ED25519_KEY), "v1.1.0", release(&good())).unwrap_err();
    assert!(ed.contains("plugin.toml.minisig"), "an Ed25519 key's signature is a .minisig, none here: {ed}");
    let rekeyed = signed_update(&installed(KEY), "v1.1.0", release(&[("plugin.toml", REKEYED), ("plugin.toml.minisig2", REKEYED_SIG)])).unwrap_err();
    assert!(rekeyed.contains("another repository or key"), "{rekeyed}");
    let missing = signed_update(&installed(KEY), "v1.1.0", release(&good()[..3])).unwrap_err();
    assert!(missing.contains("plugin.wasm.minisig2"), "{missing}");
}

#[test]
fn an_update_takes_the_folders_place_or_leaves_it_as_it_was() {
    let root = std::env::temp_dir().join(format!("mp-plugin-update-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("p-1")).unwrap();
    fs::write(root.join("p-1/plugin.toml"), "old").unwrap();
    fs::write(root.join("p-1/notes.txt"), "old").unwrap();
    put(&root, "p-1", b"new", "plugin.wasm", b"\0asm").unwrap();
    let mut names: Vec<String> = fs::read_dir(&root).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, ["p-1"], "nothing left beside it");
    assert_eq!(fs::read(root.join("p-1/plugin.toml")).unwrap(), b"new");
    assert_eq!(fs::read(root.join("p-1/plugin.wasm")).unwrap(), b"\0asm");
    assert!(!root.join("p-1/notes.txt").exists(), "the folder is the release's");
    assert!(put(&root, "p-2", b"new", "plugin.wasm", b"").is_err(), "no folder to replace");
    assert!(!root.join(".p-2.update").exists() && !root.join("p-2").exists());
    // Stopped between the two moves: its folder put back at the next start, the new one let go.
    fs::rename(root.join("p-1"), root.join(".p-1.old")).unwrap();
    fs::create_dir_all(root.join(".p-1.update")).unwrap();
    recover(&root);
    let mut names: Vec<String> = fs::read_dir(&root).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    assert_eq!(names, ["p-1"], "put back, nothing left beside it");
    let _ = fs::remove_dir_all(&root);
}

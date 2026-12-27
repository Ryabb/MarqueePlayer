use super::*;

fn with(plugin: &str, rest: &str) -> Result<Manifest, ManifestError> {
    Manifest::parse(&format!("[plugin]\nname = \"N\"\nversion = \"1\"\napi = 1\n{plugin}\n{rest}"))
}

#[test]
fn a_manifest_reads_as_written() {
    let m = Manifest::parse(r#"
        [plugin]
        id = "now-playing-file"
        name = "Now playing to a file"
        version = "1.0.0"
        api = 1
        author = "Someone"
        description = "Writes the playing track to a text file."

        [permissions]
        network = ["$server", "Covers.Example.com", "music.example:4600", "api.example:443"]
        listening = true

        [[pages]]
        id = "picks"
        title = "Picks"
        icon = "sparkle"

        [[pages]]
        id = "queue.status"
        title = "Status"
        sidebar = false
    "#).unwrap();
    assert_eq!((m.id.as_str(), m.name.as_str(), m.entry.as_str()), ("now-playing-file", "Now playing to a file", "plugin.wasm"));
    assert_eq!(m.permissions.network, vec![
        Network::Host("api.example".into()),
        Network::Host("covers.example.com".into()),
        Network::Host("music.example:4600".into()),
        Network::SignedInServer,
    ]);
    assert!(m.permissions.listening);
    assert_eq!(m.pages, [
        PageDecl { id: "picks".into(), title: "Picks".into(), icon: "sparkle".into(), sidebar: true, settings: false },
        PageDecl { id: "queue.status".into(), title: "Status".into(), icon: String::new(), sidebar: false, settings: false },
    ]);
    assert!(m.unknown.is_empty());
}

#[test]
fn pages_need_an_id_of_their_own_and_a_title() {
    let page = |s: &str| with("id = \"ok-id\"", &format!("[[pages]]\n{s}"));
    assert_eq!(page("title = \"T\"").unwrap_err(), ManifestError::Missing("pages.id"));
    assert_eq!(page("id = \"p\"").unwrap_err(), ManifestError::Missing("pages.title"));
    assert!(page("id = \"Bad Id\"\ntitle = \"T\"").is_err());
    assert!(with("id = \"ok-id\"", "[[pages]]\nid = \"p\"\ntitle = \"A\"\n[[pages]]\nid = \"p\"\ntitle = \"B\"").is_err(), "twice");
    let nine: String = (0..9).map(|i| format!("[[pages]]\nid = \"p{i}\"\ntitle = \"T\"\n")).collect();
    assert!(with("id = \"ok-id\"", &nine).unwrap_err().to_string().contains("more than 8"));
    assert_eq!(page("id = \"p\"\ntitle = \"T\"\nbadge = 1").unwrap().unknown, ["pages.badge"]);
}

#[test]
fn a_page_of_settings_is_never_in_the_sidebar_and_there_is_one_at_most() {
    let m = with("id = \"ok-id\"", "[[pages]]\nid = \"options\"\ntitle = \"Options\"\nsettings = true\nsidebar = true").unwrap();
    assert_eq!((m.pages[0].settings, m.pages[0].sidebar), (true, false));
    assert!(m.unknown.is_empty());
    let two = "[[pages]]\nid = \"a\"\ntitle = \"A\"\nsettings = true\n[[pages]]\nid = \"b\"\ntitle = \"B\"\nsettings = true";
    assert!(with("id = \"ok-id\"", two).unwrap_err().to_string().contains("more than one page of settings"));
}

#[test]
fn controls_go_where_they_say_a_few_at_most() {
    let control = |s: &str| with("id = \"ok-id\"", s);
    let m = control("[[controls]]\nid = \"radio\"\nlabel = \" Start radio \"\nplace = \"song\"").unwrap();
    assert_eq!(m.controls, [ControlDecl { id: "radio".into(), label: "Start radio".into(), place: Place::Song, icon: String::new() }]);
    let m = control("[[controls]]\nid = \"keep\"\nlabel = \"Keep going\"\nplace = \"queue\"\nicon = \"radio\"").unwrap();
    assert_eq!(m.controls, [ControlDecl { id: "keep".into(), label: "Keep going".into(), place: Place::Queue, icon: "radio".into() }]);
    let two = "[[controls]]\nid = \"a\"\nlabel = \"A\"\nplace = \"queue\"\n[[controls]]\nid = \"b\"\nlabel = \"B\"\nplace = \"queue\"";
    assert!(control(two).unwrap_err().to_string().contains("more than 1 for the place \"queue\""));
    let bar = control("[[controls]]\nid = \"r\"\nlabel = \"Radio\"\nplace = \"player\"\nicon = \"radio\"").unwrap();
    assert_eq!(bar.controls[0].place, Place::Player);
    let menus = control("[[controls]]\nid = \"a\"\nlabel = \"A\"\nplace = \"album\"\n[[controls]]\nid = \"p\"\nlabel = \"P\"\nplace = \"playlist\"\n[[controls]]\nid = \"r\"\nlabel = \"R\"\nplace = \"artist\"").unwrap();
    assert_eq!(menus.controls.iter().map(|c| c.place).collect::<Vec<_>>(), [Place::Album, Place::Playlist, Place::Artist]);
    assert_eq!(control("[[controls]]\nid = \"r\"\nplace = \"song\"").unwrap_err(), ManifestError::Missing("controls.label"));
    assert_eq!(control("[[controls]]\nid = \"r\"\nlabel = \"R\"").unwrap_err(), ManifestError::Missing("controls.place"));
    // A later app's place is left out here, and named as an unknown key is.
    let later = control("[[controls]]\nid = \"r\"\nlabel = \"R\"\nplace = \"lyrics\"\nshortcut = \"r\"").unwrap();
    assert!(later.controls.is_empty() && later.unknown == ["controls.shortcut", "controls.place \"lyrics\""], "{:?}", later.unknown);
    let many: String = (0..30).map(|i| format!("[[controls]]\nid = \"c{i}\"\nlabel = \"C\"\nplace = \"later-{i}\"\n")).collect();
    assert_eq!(control(&many).unwrap().unknown.len(), 20, "the first 20, as unknown keys are");
    let three: String = (0..3).map(|i| format!("[[controls]]\nid = \"c{i}\"\nlabel = \"C\"\nplace = \"song\"\n")).collect();
    assert!(control(&three).unwrap_err().to_string().contains("more than 2 for the place \"song\""));
    assert!(control("[[controls]]\nid = \"c\"\nlabel = \"A\"\nplace = \"song\"\n[[controls]]\nid = \"c\"\nlabel = \"B\"\nplace = \"song\"").is_err(), "twice");
}

#[test]
fn the_signed_in_server_is_reachable_only_while_signed_in() {
    let p = with("id = \"ok-id\"", "[permissions]\nnetwork = [\"$server\", \"api.example\"]").unwrap().permissions;
    assert!(p.may_reach("api.example", None) && p.may_reach("API.example", None));
    assert!(!p.may_reach("music.example", None));
    assert!(p.may_reach("music.example", Some("music.example")));
    assert!(!p.may_reach("other.example", Some("music.example")));
}

#[test]
fn a_domain_reaches_every_host_under_it_and_nothing_else() {
    let p = with("id = \"ok-id\"", "[permissions]\nnetwork = [\"*.Archive.org\"]").unwrap().permissions;
    assert_eq!(p.network, [Network::Domain("archive.org".into())]);
    assert_eq!(p.network[0].to_string(), "*.archive.org");
    assert!(p.may_reach("ia800204.us.archive.org", None) && p.may_reach("DN7.ca.Archive.org", None));
    for not in ["archive.org", "evilarchive.org", "archive.org.example", "x.archive.org:8080", ".archive.org"] {
        assert!(!p.may_reach(not, None), "{not}");
    }
    for bad in ["*.org", "*", "*.", "a.*.example.com", "**.example.com", "*.example.com:443", "*.192.0.2.1", "*.ex ample.com", "*.home.arpa", "*.nas.lan", "*.box.local"] {
        let e = with("id = \"ok-id\"", &format!("[permissions]\nnetwork = [{bad:?}]")).unwrap_err();
        assert!(matches!(e, ManifestError::Invalid { key: "permissions.network", .. }), "{bad}: {e:?}");
    }
}

#[test]
fn the_library_is_read_only_when_asked_for() {
    let library = |s: &str| with("id = \"ok-id\"", s).map(|m| m.permissions.library);
    assert_eq!(library(""), Ok(false));
    assert_eq!(library("[permissions]\nlibrary = \"none\""), Ok(false));
    assert_eq!(library("[permissions]\nlibrary = \"read\""), Ok(true));
    assert!(library("[permissions]\nlibrary = \"write\"").is_err());
}

#[test]
fn searches_are_seen_only_when_asked_for() {
    let search = |s: &str| with("id = \"ok-id\"", s).map(|m| m.permissions.search);
    assert_eq!(search(""), Ok(false));
    assert_eq!(search("[permissions]\nsearch = true"), Ok(true));
    assert!(search("[permissions]\nsearch = \"yes\"").is_err());
}

#[test]
fn the_queue_is_seen_only_when_asked_for() {
    let queue = |s: &str| with("id = \"ok-id\"", s).map(|m| m.permissions.queue);
    assert_eq!(queue(""), Ok(false));
    assert_eq!(queue("[permissions]\nqueue = true"), Ok(true));
    assert!(queue("[permissions]\nqueue = 1").is_err());
}

#[test]
fn updates_name_a_github_repository_and_a_minisign_key() {
    const KEY: &str = "RWS3TAmSPWhWszrIaLaSSFDokObQrRCHcHFpAufcYTIs7xp70THJWXxC";
    let update = |s: &str| with("id = \"ok-id\"", &format!("[update]\n{s}")).map(|m| m.update);
    assert_eq!(with("id = \"ok-id\"", "").unwrap().update, None);
    assert_eq!(update(&format!("repository = \"some-one/my.plugin_2\"\nkey = \"{KEY}\"")), Ok(Some(Update { repository: "some-one/my.plugin_2".into(), key: KEY.into() })));
    assert!(update(&format!("repository = \"a/b\"\nkey = \"U0{}\"", &KEY[2..])).is_ok(), "minisign 2's");
    assert_eq!(update(&format!("key = \"{KEY}\"")), Err(ManifestError::Missing("update.repository")));
    assert_eq!(update("repository = \"a/b\""), Err(ManifestError::Missing("update.key")));
    for repo in ["a", "a/b/c", "-a/b", "a/..", "a/b c", "https://github.com/a/b", "a/"] {
        assert!(update(&format!("repository = \"{repo}\"\nkey = \"{KEY}\"")).is_err(), "{repo}");
    }
    for key in ["RWS3", &KEY[1..], "untrusted comment: minisign public key", &format!("RW{}?", &KEY[3..])] {
        assert!(update(&format!("repository = \"a/b\"\nkey = \"{key}\"")).is_err(), "{key}");
    }
}

#[test]
fn hosts_the_user_types_are_asked_for_with_the_field_s_label() {
    let user = |s: &str| with("id = \"ok-id\"", s).map(|m| m.permissions.user_network);
    assert_eq!(user(""), Ok(None));
    assert_eq!(user("[permissions]\nuser_network = \" Your server's address \""), Ok(Some("Your server's address".into())));
    assert!(user("[permissions]\nuser_network = \"  \"").is_err());
    assert!(user("[permissions]\nuser_network = true").is_err());
    assert_eq!(host(" Music.Example.net:443 "), Some("music.example.net".into()), "read as a manifest's host is");
    assert_eq!(host("music.example.net:4533"), Some("music.example.net:4533".into()));
    for typed in ["https://music.example.net", "music.example.net/rest", "3221225985", "a b", ""] {
        assert_eq!(host(typed), None, "{typed}");
    }
}

#[test]
fn unknown_keys_are_listed_not_refused() {
    let m = Manifest::parse("colour = 1\n[plugin]\nid = \"tiny\"\nname = \"N\"\nversion = \"1\"\napi = 1\nhomepage = \"x\"\n[permissions]\nfiles = true").unwrap();
    assert_eq!(m.unknown, ["colour", "permissions.files", "plugin.homepage"]);
    let many: String = (0..30).map(|i| format!("\"k{i}\u{202e}{}\" = 1\n", "x".repeat(100))).collect();
    let m = Manifest::parse(&format!("{many}[plugin]\nid = \"tiny\"\nname = \"N\"\nversion = \"1\"\napi = 1")).unwrap();
    assert_eq!((m.unknown.len(), m.unknown[0].chars().count(), m.unknown.last().unwrap().as_str()), (21, 64, "and 10 more"));
}

#[test]
fn what_is_missing_or_too_new_is_named() {
    assert_eq!(Manifest::parse(""), Err(ManifestError::Missing("[plugin]")));
    assert_eq!(with("", ""), Err(ManifestError::Missing("plugin.id")));
    assert_eq!(Manifest::parse("[plugin]\nid = \"tiny\"\nversion = \"1\"\napi = 1"), Err(ManifestError::Missing("plugin.name")));
    assert_eq!(Manifest::parse("[plugin]\nid = \"tiny\"\nname = \"N\"\nversion = \"1\"\napi = 2"), Err(ManifestError::NewerApi(2)));
    assert!(matches!(Manifest::parse("[plugin]\nid = \"tiny\"\nname = \"N\"\nversion = \"1\"\napi = 0"), Err(ManifestError::Invalid { .. })));
    assert!(matches!(Manifest::parse("[plugin"), Err(ManifestError::Syntax(_))));
    assert_eq!(Manifest::parse(&format!("# {}", "x".repeat(MAX_BYTES))), Err(ManifestError::TooLarge));
    // A name drawn as nothing would leave its entries in the app's menus with no heading.
    let blank = Manifest::parse("[plugin]\nid = \"tiny\"\nname = \"\u{200d}\u{2800}\"\nversion = \"1\"\napi = 1");
    assert_eq!(blank, Err(ManifestError::Invalid { key: "plugin.name", why: "empty".into() }));
}

#[test]
fn ids_entries_and_hosts_that_could_reach_elsewhere_are_refused() {
    for id in ["../x", "Up", "ab", "-ab", "ab-", "a b", "été", "con", "nul", "com1", "lpt9"] {
        assert!(with(&format!("id = {id:?}"), "").is_err(), "{id}");
    }
    assert!(with("id = \"comet\"", "").is_ok() && with("id = \"com\"", "").is_ok());
    for entry in ["../plugin.wasm", "dir/plugin.wasm", "plugin.wat", ".wasm", "C:plugin.wasm", ".hidden.wasm", "nul.wasm", "COM1.wasm", "con.x.wasm"] {
        assert!(with(&format!("id = \"ok-id\"\nentry = {entry:?}"), "").is_err(), "{entry}");
    }
    let hosts = |host: &str| with("id = \"ok-id\"", &format!("[permissions]\nnetwork = [{host:?}]"));
    for host in ["https://a.example", "a.example/path", "user@example.com", "a..example", "-a.example", "a.example:0", "a.example:99999", ""] {
        assert!(hosts(host).is_err(), "{host}");
    }
    // An IPv4 address only as four plain numbers, so it is one address however it is written.
    for host in ["3221225985", "0xc0.0.2.1", "192.0.513", "192.0.2.01", "192.0.2.256", "1.192.0.2.1", "a.0x1"] {
        assert!(hosts(host).is_err(), "{host}");
    }
    for host in ["192.0.2.1", "192.0.2.1:8080", "1password.example", "a.2b", "0x.example"] {
        assert!(hosts(host).is_ok(), "{host}");
    }
}

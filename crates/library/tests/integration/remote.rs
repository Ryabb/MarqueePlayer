//! A server (Navidrome) beside the music folders, one library (`library::remote`): real files
//! (tiny WAVs with ID3 tags) scanned into a database on disk, and server catalogs as the app hands
//! them over. Server-only, local-only, merged and partly merged albums; the matches that must and
//! must not happen; syncs that are repeated, stopped, shrunk; scans before and after syncs; files
//! that go and come back; a folder removed, the server disconnected; a large catalog.

#[path = "../support/scan_dump.rs"]
mod scan_dump;

use std::path::PathBuf;

use library::remote::{self, Catalog, RemoteAlbum, RemoteArtist, RemoteSong, SyncOptions, SyncReport};
use library::{ArtCache, ShelfQuery, query};
use lofty::config::WriteOptions;
use lofty::prelude::*;
use lofty::tag::{ItemKey, Tag, TagType};
use rusqlite::Connection;

#[derive(Clone, Debug)]
struct Tr {
    title: String,
    disc: Option<u32>,
    no: Option<u32>,
    secs: u32,
}

fn tr(no: u32, title: &str, secs: u32) -> Tr {
    Tr { title: title.into(), disc: None, no: Some(no), secs }
}

#[derive(Clone, Debug)]
struct Al {
    artist: String,
    title: String,
    year: Option<String>,
    mb: Option<String>,
    genre: String,
    tracks: Vec<Tr>,
}

fn al(artist: &str, title: &str, year: Option<&str>, mb: Option<&str>, tracks: Vec<Tr>) -> Al {
    Al { artist: artist.into(), title: title.into(), year: year.map(Into::into), mb: mb.map(Into::into), genre: "Rock".into(), tracks }
}

/// `n` tracks named "<prefix> 1".. with lengths 100 + 7k s.
fn tracks(prefix: &str, n: u32) -> Vec<Tr> {
    (1..=n).map(|i| tr(i, &format!("{prefix} {i}"), 100 + 7 * i)).collect()
}

/// The server's copy of `a` as album `id`: every track, or `only` these numbers (1-based index).
fn server(id: &str, a: &Al, only: Option<&[usize]>) -> RemoteAlbum {
    let songs = a
        .tracks
        .iter()
        .enumerate()
        .filter(|(i, _)| only.is_none_or(|o| o.contains(&(i + 1))))
        .map(|(_, t)| RemoteSong {
            id: format!("{id}-{}-{}", t.disc.unwrap_or(1), t.no.unwrap_or(0)),
            title: t.title.clone(),
            artist: a.artist.clone(),
            artists: vec![RemoteArtist { name: a.artist.clone(), ..Default::default() }],
            disc: t.disc,
            track: t.no,
            duration: f64::from(t.secs) + 0.4,
            genres: vec![a.genre.clone()],
            created: Some(1_600_000_000_000),
            suffix: Some("flac".into()),
            content_type: Some("audio/flac".into()),
            size: 1_000_000 + i64::from(t.secs),
            bitrate: Some(900),
            bit_depth: Some(16),
            sample_rate: Some(44_100),
            channels: Some(2),
            ..Default::default()
        })
        .collect();
    RemoteAlbum {
        id: id.into(),
        title: a.title.clone(),
        artist: a.artist.clone(),
        artists: vec![RemoteArtist { name: a.artist.clone(), ..Default::default() }],
        date: a.year.clone(),
        genres: vec![a.genre.clone()],
        label: Some("Server Label".into()),
        release_types: vec!["album".into()],
        mb_album_id: a.mb.clone(),
        created: Some(1_600_000_000_000 + id.len() as i64),
        cover_art: Some(format!("al-{id}")),
        songs,
        ..Default::default()
    }
}

fn catalog(albums: Vec<RemoteAlbum>) -> Catalog {
    Catalog { albums, complete: true, server_scan: Some("2026-11-01T00:00:00Z".into()) }
}

const SERVER: &str = "https://music.example/ (me)";

struct Lib {
    dir: PathBuf,
    conn: Connection,
    art: ArtCache,
    started: i64,
}

impl Lib {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("mp-remote-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("music")).unwrap();
        let conn = library::db::open(&dir.join("library.db")).unwrap();
        let art = ArtCache::new(dir.join("art"));
        Lib { dir, conn, art, started: library::db::now_ms() }
    }

    fn music(&self) -> PathBuf {
        self.dir.join("music")
    }

    /// Album `a` as files in `folder`: every track, or `only` these (1-based index).
    fn files(&self, folder: &str, a: &Al, only: Option<&[usize]>) {
        for (i, t) in a.tracks.iter().enumerate() {
            if only.is_some_and(|o| !o.contains(&(i + 1))) {
                continue;
            }
            let disc = t.disc.map(|d| format!("{d}-")).unwrap_or_default();
            self.wav(&format!("{folder}/{disc}{:02} {}.wav", t.no.unwrap_or(0), t.title), a, t);
        }
    }

    /// One short WAV (100 Hz, 8-bit mono: `secs` long in `secs * 100` bytes) with ID3 tags.
    fn wav(&self, rel: &str, a: &Al, t: &Tr) {
        let path = self.music().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let rate = 100u32;
        let data = vec![0x80u8; (t.secs * rate) as usize];
        let mut w = Vec::new();
        w.extend_from_slice(b"RIFF");
        w.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        w.extend_from_slice(b"WAVEfmt ");
        w.extend_from_slice(&16u32.to_le_bytes());
        w.extend_from_slice(&1u16.to_le_bytes());
        w.extend_from_slice(&1u16.to_le_bytes());
        w.extend_from_slice(&rate.to_le_bytes());
        w.extend_from_slice(&rate.to_le_bytes());
        w.extend_from_slice(&1u16.to_le_bytes());
        w.extend_from_slice(&8u16.to_le_bytes());
        w.extend_from_slice(b"data");
        w.extend_from_slice(&(data.len() as u32).to_le_bytes());
        w.extend_from_slice(&data);
        std::fs::write(&path, w).unwrap();
        let mut tag = Tag::new(TagType::Id3v2);
        tag.insert_text(ItemKey::AlbumArtist, a.artist.clone());
        tag.insert_text(ItemKey::TrackArtist, a.artist.clone());
        tag.insert_text(ItemKey::AlbumTitle, a.title.clone());
        tag.insert_text(ItemKey::TrackTitle, t.title.clone());
        tag.insert_text(ItemKey::Genre, "Local Genre".into());
        if let Some(n) = t.no {
            tag.set_track(n);
        }
        if let Some(d) = t.disc {
            tag.set_disk(d);
        }
        if let Some(y) = &a.year {
            tag.insert_text(ItemKey::RecordingDate, y.clone());
        }
        if let Some(mb) = &a.mb {
            tag.insert_text(ItemKey::MusicBrainzReleaseId, mb.clone());
        }
        tag.save_to_path(&path, WriteOptions::default()).unwrap();
    }

    fn scan(&mut self) -> library::scan::Report {
        let roots = vec![self.music()];
        let r = library::scan::scan(&mut self.conn, &self.art, &roots, &|_| {}).unwrap();
        assert!(r.errors.is_empty(), "{:?}", r.errors);
        r
    }

    fn sync(&mut self, albums: Vec<RemoteAlbum>) -> SyncReport {
        self.sync_with(&catalog(albums), &SyncOptions::default())
    }

    fn sync_with(&mut self, c: &Catalog, opts: &SyncOptions) -> SyncReport {
        remote::sync(&mut self.conn, SERVER, c, opts).unwrap_or_else(|e| panic!("{e}"))
    }

    fn reconcile(&mut self) -> remote::Reconciled {
        remote::reconcile(&mut self.conn).unwrap()
    }

    fn one(&self, sql: &str) -> i64 {
        self.conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    /// Each album and its tracks, as a list shows them: album title, artist, where it is (a
    /// folder or the server), its server id; each track's numbers, title, whether it is a file
    /// and its song id.
    fn rows(&self) -> Vec<String> {
        let mut st = self
            .conn
            .prepare(
                "SELECT a.title, a.album_artist, CASE WHEN a.folder LIKE 'navidrome:%' THEN 'server' ELSE 'folder' END, COALESCE(a.remote_id, '-'),
                        COALESCE(t.disc_no, 1), COALESCE(t.track_no, 0), t.title, CASE WHEN t.path LIKE 'navidrome:%' THEN 'server' ELSE 'file' END,
                        COALESCE(t.remote_id, '-')
                 FROM tracks t JOIN albums a ON a.id = t.album_id ORDER BY a.title, a.album_artist, a.id, 5, 6, t.title",
            )
            .unwrap();
        st.query_map([], |r| {
            Ok(format!(
                "{} / {} [{} {}] {}-{} {} ({} {})",
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?
            ))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
    }

    /// Albums: (title, artist, number of tracks, file tracks).
    fn albums(&self) -> Vec<(String, String, i64, i64)> {
        let mut st = self
            .conn
            .prepare(
                "SELECT a.title, a.album_artist, COUNT(t.id), COALESCE(SUM(t.path NOT LIKE 'navidrome:%'), 0) FROM albums a LEFT JOIN tracks t ON t.album_id = a.id
                 GROUP BY a.id ORDER BY a.title, a.album_artist, a.date",
            )
            .unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).unwrap().map(Result::unwrap).collect()
    }

    /// `dump`, with what differs between two libraries of the same music in two folders written
    /// at two moments taken out: the folder (`<music>`), the files' times, the folders' art
    /// fingerprints, the albums' dates.
    fn shape(&self) -> Vec<(&'static str, String)> {
        let music = self.music().to_string_lossy().into_owned();
        let forms = [music.clone(), music.to_lowercase(), music.replace('\\', "/"), music.to_lowercase().replace('\\', "/")];
        self.dump()
            .into_iter()
            .map(|(w, s)| {
                let s = s
                    .lines()
                    .map(|l| {
                        let mut l = l.to_owned();
                        for f in &forms {
                            l = l.replace(f.as_str(), "<music>");
                        }
                        let mut cols: Vec<String> = l.split(" | ").map(str::to_owned).collect();
                        let mask: &[usize] = match w {
                            "tracks" => &[7],
                            "albums" => &[13, 17, 18],
                            _ => &[],
                        };
                        for &i in mask {
                            if let Some(c) = cols.get_mut(i) {
                                *c = "*".into();
                            }
                        }
                        cols.join(" | ")
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                (w, s)
            })
            .collect()
    }

    /// Everything a user sees and owns (`scan_dump`), plus the server's columns.
    fn dump(&self) -> Vec<(&'static str, String)> {
        let mut d = scan_dump::dump(&self.conn, self.started, 0);
        let q = |sql: &str| -> String {
            let mut st = self.conn.prepare(sql).unwrap();
            let n = st.column_count();
            st.query_map([], |r| {
                Ok((0..n)
                    .map(|i| match r.get::<_, rusqlite::types::Value>(i).unwrap() {
                        rusqlite::types::Value::Text(t) => t,
                        rusqlite::types::Value::Null => "-".into(),
                        v => format!("{v:?}"),
                    })
                    .collect::<Vec<_>>()
                    .join(" | "))
            })
                .unwrap()
                .map(Result::unwrap)
                .collect::<Vec<_>>()
                .join("\n")
        };
        d.push(("track remote ids", q("SELECT path, remote_id FROM tracks ORDER BY path")));
        d.push(("album remote ids", q("SELECT key, remote_id, remote_art FROM albums ORDER BY key")));
        d.push(("mb track ids", q("SELECT t.path, g.mb_track_id FROM track_tags g JOIN tracks t ON t.id = g.track_id ORDER BY t.path")));
        d
    }
}

impl Drop for Lib {
    fn drop(&mut self) {
        // The database file closed first: Windows does not remove a file that is open.
        if let Ok(c) = Connection::open_in_memory() {
            drop(std::mem::replace(&mut self.conn, c));
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn id_of(lib: &Lib, sql: &str) -> i64 {
    lib.one(sql)
}

#[test]
fn a_catalog_part_replaces_the_previous_stream_version() {
    let mut lib = Lib::new("stream-part");
    let mut album = server("a", &al("Quartet", "Studio", None, None, tracks("Track", 1)), None);
    lib.sync(vec![album.clone()]);
    let id = lib.one("SELECT id FROM tracks WHERE remote_id IS NOT NULL");
    let legacy = remote::stream_info(&lib.conn, id).unwrap().unwrap();
    assert!(legacy.part_key.is_none());
    for part in ["/library/parts/1/100/file.flac", "/library/parts/1/101/file.flac"] {
        album.songs[0].part_key = Some(part.into());
        lib.sync(vec![album.clone()]);
        let stream = remote::stream_info(&lib.conn, id).unwrap().unwrap();
        assert_eq!(stream.part_key.as_deref(), Some(part));
        assert_eq!(stream.size, legacy.size);
    }
}

/// A library of a server alone: its albums and tracks are rows like any other, filled by the
/// scanner's rules (artists, genres, label, dates, release type, sort), dated by the server, and
/// every page, search and smart playlist finds them.
#[test]
fn a_server_alone_is_a_library() {
    let mut lib = Lib::new("server-only");
    let mut jazz = server("j1", &al("Miles Example", "Blue Tuesday", Some("1959-08-17"), None, tracks("Blue", 3)), None);
    jazz.genres = vec!["Jazz".into()];
    for s in &mut jazz.songs {
        s.genres = vec!["Jazz".into(), "Modal".into()];
    }
    jazz.songs[1].artist = "Miles Example feat. Guest Horn".into();
    jazz.songs[1].artists.push(RemoteArtist { name: "Guest Horn".into(), ..Default::default() });
    jazz.artist_sort = Some("Example, Miles".into());
    jazz.created = Some(1_500_000_000_000);
    jazz.release_types = vec!["album".into(), "live".into()];
    let mut various = server("v1", &al("Various Artists", "Hits Today", Some("2020"), Some("ABCD-1"), tracks("Hit", 2)), None);
    various.compilation = true;
    various.songs[0].artist = "Singer One".into();
    various.songs[0].artists = vec![RemoteArtist { name: "Singer One".into(), ..Default::default() }];
    various.songs[1].artist = "Singer Two".into();
    various.songs[1].artists = vec![RemoteArtist { name: "Singer Two".into(), ..Default::default() }];
    let r = lib.sync(vec![jazz, various]);
    assert_eq!((r.albums, r.songs, r.changed_albums, r.changed_songs, r.interrupted), (2, 5, 2, 5, false));
    assert_eq!(remote::counts(&lib.conn).unwrap(), remote::Counts { local: 0, server: 5, both: 0 });
    assert_eq!(
        lib.rows(),
        [
            "Blue Tuesday / Miles Example [server j1] 1-1 Blue 1 (server j1-1-1)",
            "Blue Tuesday / Miles Example [server j1] 1-2 Blue 2 (server j1-1-2)",
            "Blue Tuesday / Miles Example [server j1] 1-3 Blue 3 (server j1-1-3)",
            "Hits Today / Various Artists [server v1] 1-1 Hit 1 (server v1-1-1)",
            "Hits Today / Various Artists [server v1] 1-2 Hit 2 (server v1-1-2)",
        ]
    );
    // Album values as the scanner works them out.
    let jazz_id = id_of(&lib, "SELECT id FROM albums WHERE remote_id = 'j1'");
    let facts = query::album_facts(&lib.conn, jazz_id).unwrap().unwrap();
    assert_eq!(facts.key, "nd:j1");
    assert_eq!(facts.folder, "navidrome:album/j1");
    assert_eq!((facts.date.as_deref(), facts.label.as_deref(), facts.release_type.as_deref()), (Some("1959-08-17"), Some("Server Label"), Some("album; live")));
    assert_eq!((facts.added_at, facts.added_source.as_deref()), (1_500_000_000_000, Some("server")));
    assert_eq!(facts.genres, ["Jazz", "Modal"]);
    assert_eq!(facts.first_track, None, "no file to look in for art");
    assert_eq!(facts.album_artist_sort.as_deref(), Some("Example, Miles"));
    let various_id = id_of(&lib, "SELECT id FROM albums WHERE remote_id = 'v1'");
    let facts = query::album_facts(&lib.conn, various_id).unwrap().unwrap();
    assert_eq!((facts.key.as_str(), facts.compilation), ("mb:abcd-1", true), "keyed by its release, as a local copy would be");
    let a = query::album(&lib.conn, jazz_id).unwrap().unwrap();
    assert!(a.remote_only);
    assert_eq!((a.remote_id.as_deref(), a.remote_art.as_deref()), (Some("j1"), Some("al-j1")));
    // Tracks: streamable, no file.
    let t = query::track_by_remote(&lib.conn, "j1-1-2").unwrap().unwrap();
    assert!(t.is_remote());
    assert_eq!(t.artist, "Miles Example feat. Guest Horn");
    assert_eq!((t.audio.codec, t.audio.bit_depth, t.audio.sample_rate), (library::audio::Codec::Flac, Some(16), Some(44_100)));
    assert_eq!(remote::stream_info(&lib.conn, t.id).unwrap().unwrap(), remote::StreamInfo {
        song_id: "j1-1-2".into(),
        part_key: None,
        suffix: Some("flac".into()),
        content_type: Some("audio/flac".into()),
        size: 1_000_114,
        bitrate_kbps: Some(900),
    });
    assert_eq!(query::track_artists(&lib.conn, t.id).unwrap().iter().map(|a| (a.name.as_str(), a.featured)).collect::<Vec<_>>(), [
        ("Miles Example", false),
        ("Guest Horn", true)
    ]);
    // Pages.
    let titles = |v: Vec<library::Album>| v.into_iter().map(|a| a.title).collect::<Vec<_>>();
    assert_eq!(titles(query::shelf(&lib.conn, &ShelfQuery::RecentlyAdded, 10).unwrap()), ["Hits Today", "Blue Tuesday"], "by the server's dates");
    assert_eq!(titles(query::shelf(&lib.conn, &ShelfQuery::RecentlyReleased, 10).unwrap()), ["Hits Today", "Blue Tuesday"]);
    assert_eq!(titles(query::shelf(&lib.conn, &ShelfQuery::Genre { name: "jazz".into() }, 10).unwrap()), ["Blue Tuesday"]);
    assert_eq!(titles(query::shelf(&lib.conn, &ShelfQuery::Label { name: "server label".into() }, 10).unwrap()).len(), 2);
    assert_eq!(titles(query::all_albums(&lib.conn, query::AlbumSort::Artist, false).unwrap()), ["Blue Tuesday", "Hits Today"], "Example, Miles before Various");
    let s = query::search(&lib.conn, "guest horn", 10).unwrap();
    assert_eq!(s.artists.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["Guest Horn"]);
    let s = query::search(&lib.conn, "hit 2", 10).unwrap();
    assert_eq!(s.tracks.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(), ["Hit 2"]);
    let singer = query::find_artist(&lib.conn, "Singer One").unwrap().unwrap();
    let (own, appears) = query::artist_albums(&lib.conn, singer.id).unwrap();
    assert_eq!((own.len(), titles(appears)), (0, vec!["Hits Today".to_owned()]));
    let index: Vec<String> = query::album_artists(&lib.conn).unwrap().into_iter().map(|g| g.name).collect();
    assert_eq!(index, ["Miles Example", "Various Artists"]);
    // Smart playlists: genre, and a path rule (a server track has none).
    let smart = |rules: &str| {
        let s = library::smart::Smart::from_json(&format!(r#"{{"v":1,"match":"all","rules":[{rules}]}}"#));
        let mut ids = library::smart::evaluate_ids(&lib.conn, &s, None, library::smart::Ctx::new(2_000_000_000, 0)).unwrap().0;
        ids.sort_unstable();
        ids.len()
    };
    assert_eq!(smart(r#"{"field":"genre","op":"is","value":"Modal"}"#), 3);
    assert_eq!(smart(r#"{"field":"path","op":"contains","value":"navidrome"}"#), 0);
    assert_eq!(smart(r#"{"field":"format","op":"is","value":"FLAC"}"#), 5);
    // What has no file says so.
    assert_eq!(library::meta::read(std::path::Path::new(&t.path), library::meta::ReadOptions::TAGS).unwrap_err(), remote::NO_FILE);
    assert!(library::edit::support(std::path::Path::new(&t.path)).is_err());
    assert!(library::lyrics::load(std::path::Path::new(&t.path)).is_none());
    assert!(library::tags::read(std::path::Path::new(&t.path), false).is_err());
    let all = query::album_tracks(&lib.conn, jazz_id).unwrap();
    let m3u = library::m3u::export(&all, &lib.dir.join("x.m3u8"), false);
    assert_eq!((m3u.lines().count(), library::m3u::skipped(&all)), (1, 3), "a server track has no file to list");
    assert!(query::track_paths(&lib.conn).unwrap().is_empty());
    // A play and a favourite are the user's own, as for any track.
    query::record_play(&lib.conn, t.id).unwrap();
    query::toggle_favourite_track(&lib.conn, t.id).unwrap();
    assert_eq!(titles(query::shelf(&lib.conn, &ShelfQuery::RecentlyPlayed, 10).unwrap()), ["Blue Tuesday"]);
    let s = remote::server(&lib.conn).unwrap().unwrap();
    assert_eq!((s.identity.as_str(), s.server_scan.as_deref(), s.synced_at.is_some(), s.sync_started), (SERVER, Some("2026-11-01T00:00:00Z"), true, None));
}

/// The same albums in both: nothing listed twice, local paths, tags and dates kept, the server's
/// ids on the rows; by release id and by artist and title alike.
#[test]
fn the_same_albums_in_both_are_listed_once() {
    let mut lib = Lib::new("merged");
    let one = al("Band", "One", Some("2001"), Some("mb-one"), tracks("One", 4));
    let two = al("Other Band", "Two", Some("1999"), None, tracks("Two", 3));
    lib.files("Band/One", &one, None);
    lib.files("Other/Two", &two, None);
    lib.scan();
    let before = lib.dump();
    let albums_before = lib.albums();
    let mut s1 = server("s1", &one, None);
    s1.title = "ONE".into(); // the server spells it otherwise: the file's spelling stays
    let r = lib.sync(vec![s1, server("s2", &two, None)]);
    assert_eq!((r.attached, r.merged), (7, 0));
    assert_eq!(remote::counts(&lib.conn).unwrap(), remote::Counts { local: 0, server: 0, both: 7 });
    assert_eq!(lib.albums(), albums_before, "no album twice");
    // Everything as the files say it; only the server's ids added.
    let after = lib.dump();
    for ((what, a), (_, b)) in before.iter().zip(&after) {
        if *what != "track remote ids" && *what != "album remote ids" {
            assert_eq!(a, b, "{what} unchanged");
        }
    }
    assert!(lib.rows().iter().all(|r| r.contains("(file ")), "{:#?}", lib.rows());
    let one_id = id_of(&lib, "SELECT id FROM albums WHERE key = 'mb:mb-one'");
    let a = query::album(&lib.conn, one_id).unwrap().unwrap();
    assert_eq!((a.title.as_str(), a.remote_id.as_deref(), a.remote_only), ("One", Some("s1"), false));
    assert_eq!(query::album_facts(&lib.conn, one_id).unwrap().unwrap().genres, ["Local Genre"], "the files' genre, not the server's");
    let t = query::track_by_remote(&lib.conn, "s2-1-2").unwrap().unwrap();
    assert!(!t.is_remote() && t.path.ends_with("02 Two 2.wav"));
}

/// The matches that must not happen (two rows is the safe failure), and the ones that must.
#[test]
fn uncertain_albums_stay_apart() {
    let mut lib = Lib::new("uncertain");
    // Standard edition on disk; the server has the deluxe edition: another title, or the same
    // title with other release ids, or the same title of another year.
    let standard = al("Singer", "Album", Some("2001"), None, tracks("Song", 10));
    let mut deluxe_tracks = tracks("Song", 10);
    deluxe_tracks.extend((11..=14).map(|i| tr(i, &format!("Bonus {i}"), 300)));
    lib.files("Singer/Album", &standard, None);
    let deluxe_titled = al("Singer", "Album (Deluxe Edition)", Some("2001"), None, deluxe_tracks.clone());
    let deluxe_reissue = al("Singer", "Album", Some("2011"), None, deluxe_tracks.clone());
    // A two-disc set, on disk and on the server.
    let mut two_disc = al("Orchestra", "Complete Works", Some("2005"), None, Vec::new());
    for d in 1..=2 {
        for n in 1..=3 {
            two_disc.tracks.push(Tr { title: format!("Part {d}.{n}"), disc: Some(d), no: Some(n), secs: 200 + d * 10 + n });
        }
    }
    lib.files("Orchestra/Complete Works", &two_disc, None);
    // "Greatest Hits" by two artists: only one on disk.
    let hits_a = al("Artist A", "Greatest Hits", None, None, tracks("A hit", 4));
    let hits_b = al("Artist B", "Greatest Hits", None, None, tracks("B hit", 4));
    lib.files("A/Greatest Hits", &hits_a, None);
    // Two self-titled albums of one band, years 1994 and 2001, on disk; and on the server.
    let blue = al("Weez", "Weez", Some("1994"), None, tracks("Blue", 5));
    let green = al("Weez", "Weez", Some("2001"), None, tracks("Green", 5));
    lib.files("Weez/Weez (1994)", &blue, None);
    lib.files("Weez/Weez (2001)", &green, None);
    // Two undated copies of one title by one artist with different songs: neither can be told.
    let x1 = al("Twin", "Same", None, None, tracks("First", 3));
    let x2 = al("Twin", "Same", None, None, tracks("Second", 3));
    lib.files("Twin/Same 1", &x1, None);
    lib.files("Twin/Same 2", &x2, None);
    lib.scan();
    let files_before = lib.one("SELECT COUNT(*) FROM tracks");
    let albums_before = lib.one("SELECT COUNT(*) FROM albums");
    lib.sync(vec![
        server("deluxe-titled", &deluxe_titled, None),
        server("deluxe-reissue", &deluxe_reissue, None),
        server("works", &two_disc, None),
        server("hits-a", &hits_a, None),
        server("hits-b", &hits_b, None),
        server("weez-2001", &green, None),
        server("weez-1994", &blue, None),
        server("same", &al("Twin", "Same", None, None, tracks("Third", 3)), None),
    ]);
    let held = |rid: &str| -> (i64, i64) {
        lib.conn
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(t.path NOT LIKE 'navidrome:%'), 0) FROM tracks t JOIN albums a ON a.id = t.album_id WHERE a.remote_id = ?1",
                [rid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap()
    };
    assert_eq!(held("deluxe-titled"), (14, 0), "another title: an album of its own");
    assert_eq!(held("deluxe-reissue"), (14, 0), "another year: an album of its own");
    assert_eq!(held("works"), (6, 6), "both discs, every track matched by disc and number");
    assert_eq!(held("hits-a"), (4, 4));
    assert_eq!(held("hits-b"), (4, 0), "the other artist's Greatest Hits stays apart");
    assert_eq!(held("weez-1994"), (5, 5), "the self-titled album of its year");
    assert_eq!(held("weez-2001"), (5, 5));
    assert_eq!(held("same"), (3, 0), "either undated copy could be it: neither is taken");
    assert_eq!(lib.one("SELECT COUNT(*) FROM tracks WHERE path NOT LIKE 'navidrome:%'"), files_before, "no file's row lost or doubled");
    assert_eq!(lib.one("SELECT COUNT(*) FROM albums"), albums_before + 4);
    let blue_files: i64 = lib.one(
        "SELECT COUNT(*) FROM tracks t JOIN albums a ON a.id = t.album_id WHERE a.remote_id = 'weez-1994' AND t.title LIKE 'Blue%' AND t.path NOT LIKE 'navidrome:%'",
    );
    assert_eq!(blue_files, 5);
    // Same title, other release ids: apart even with the same songs.
    let mut lib2 = Lib::new("uncertain-mb");
    let local = al("Singer", "Album", None, Some("release-a"), tracks("Song", 5));
    lib2.files("Singer/Album", &local, None);
    lib2.scan();
    let mut other = local.clone();
    other.mb = Some("release-b".into());
    lib2.sync(vec![server("other-release", &other, None)]);
    assert_eq!(lib2.one("SELECT COUNT(*) FROM albums"), 2);
    assert_eq!(lib2.one("SELECT COUNT(*) FROM tracks WHERE remote_id IS NOT NULL AND path NOT LIKE 'navidrome:%'"), 0);
    // The same songs on disk without release ids: the server's release joins them by name.
    let mut lib3 = Lib::new("uncertain-name");
    let mut untagged = local.clone();
    untagged.mb = None;
    lib3.files("Singer/Album", &untagged, None);
    lib3.scan();
    lib3.sync(vec![server("tagged", &local, None)]);
    assert_eq!(lib3.one("SELECT COUNT(*) FROM albums"), 1);
    assert_eq!(remote::counts(&lib3.conn).unwrap().both, 5);
}

/// Running a sync twice changes nothing; one stopped after every batch and run again ends as one
/// that was not stopped.
#[test]
fn a_sync_is_idempotent_and_picks_up_where_it_stopped() {
    let build = |lib: &Lib| {
        for i in 0..6 {
            lib.files(&format!("L/{i}"), &al(&format!("Artist {i}"), &format!("Album {i}"), Some("2000"), None, tracks("T", 4)), Some(&[1, 3]));
        }
    };
    let albums: Vec<RemoteAlbum> = (0..12)
        .map(|i| server(&format!("r{i}"), &al(&format!("Artist {}", i % 6), &format!("Album {i}"), Some("2000"), None, tracks("T", 4)), None))
        .collect();
    let opts = SyncOptions { batch_songs: Some(8), ..Default::default() };
    let mut whole = Lib::new("whole");
    build(&whole);
    whole.scan();
    let first = whole.sync_with(&catalog(albums.clone()), &opts);
    assert!(first.batches >= 6, "{first:?}");
    let want = whole.shape();
    let changes = whole.conn.total_changes();
    let again = whole.sync_with(&catalog(albums.clone()), &opts);
    assert_eq!((again.changed_albums, again.changed_songs, again.attached, again.merged), (0, 0, 0, 0));
    assert!(whole.conn.total_changes() - changes <= 2, "only the server's sync times are written: {}", whole.conn.total_changes() - changes);
    scan_dump::assert_same(&want, &whole.shape(), "synced twice");

    let mut stopped = Lib::new("stopped");
    stopped.started = whole.started;
    build(&stopped);
    stopped.scan();
    let mut runs = 0;
    loop {
        runs += 1;
        let r = stopped.sync_with(&catalog(albums.clone()), &SyncOptions { stop_after: Some(1), ..opts.clone() });
        if !r.interrupted {
            break;
        }
        assert!(remote::server(&stopped.conn).unwrap().unwrap().sync_started.is_some());
        assert!(runs < 50);
    }
    assert!(runs > 3);
    scan_dump::assert_same(&want, &stopped.shape(), "stopped after every batch");
    assert_eq!(remote::server(&stopped.conn).unwrap().unwrap().sync_started, None);
}

/// What the server no longer lists: a server-only track goes with its plays, a file's row only
/// loses its id; an empty or much smaller listing removes nothing unless confirmed, and an
/// incomplete one never removes.
#[test]
fn server_removals_and_the_shrink_guard() {
    let mut lib = Lib::new("removals");
    let a = al("Band", "Kept", Some("2001"), None, tracks("K", 3));
    lib.files("Band/Kept", &a, Some(&[1]));
    lib.scan();
    let mut big: Vec<RemoteAlbum> = vec![server("kept", &a, None)];
    big.extend((0..10).map(|i| server(&format!("x{i}"), &al("Many", &format!("M{i}"), None, None, tracks("M", 3)), None)));
    lib.sync(big.clone());
    assert_eq!(remote::counts(&lib.conn).unwrap(), remote::Counts { local: 0, server: 32, both: 1 });
    let gone = query::track_by_remote(&lib.conn, "kept-1-2").unwrap().unwrap();
    query::record_play(&lib.conn, gone.id).unwrap();
    // One song and one album gone; the file's song too.
    let mut fewer = big.clone();
    fewer[0].songs.retain(|s| s.id == "kept-1-3");
    fewer.pop();
    let r = lib.sync(fewer.clone());
    assert_eq!((r.removed_songs, r.removed_albums, r.held), (5, 1, None));
    assert!(query::track(&lib.conn, gone.id).unwrap().is_none());
    assert_eq!(lib.one(&format!("SELECT COUNT(*) FROM plays WHERE track_id = {}", gone.id)), 0, "its plays go with it, as a deleted file's");
    assert_eq!(remote::counts(&lib.conn).unwrap(), remote::Counts { local: 1, server: 28, both: 0 }, "the file stays, without the server's id");
    assert_eq!(lib.one("SELECT COUNT(*) FROM albums WHERE title = 'M9'"), 0);
    // Incomplete: nothing removed.
    let r = lib.sync_with(&Catalog { albums: fewer[..2].to_vec(), complete: false, server_scan: None }, &SyncOptions::default());
    assert_eq!(r.removed_songs, 0);
    assert_eq!(remote::counts(&lib.conn).unwrap().server, 28);
    // Empty and complete: held.
    let before = lib.dump();
    let r = lib.sync(Vec::new());
    assert_eq!(r.held, Some(remote::Held { missing: 28, known: 28 }));
    assert_eq!(r.removed_songs, 0);
    scan_dump::assert_same(&before, &lib.dump(), "an empty listing removes nothing");
    assert!(remote::server(&lib.conn).unwrap().unwrap().synced_at.is_some());
    // Confirmed: removed.
    let r = lib.sync_with(&catalog(Vec::new()), &SyncOptions { confirm_removal: true, ..Default::default() });
    assert_eq!((r.removed_songs, r.held), (28, None));
    assert_eq!(remote::counts(&lib.conn).unwrap(), remote::Counts { local: 1, server: 0, both: 0 });
    assert_eq!(lib.one("SELECT COUNT(*) FROM albums"), 1);
}

/// Files first or the server first: the same library.
#[test]
fn scan_then_sync_and_sync_then_scan_agree() {
    let both = al("Band", "Both", Some("2001"), Some("mb-both"), tracks("Both", 4));
    let part = al("Band", "Part", Some("2003"), None, tracks("Part", 5));
    let named = al("Duo", "Named", None, None, tracks("Named", 3));
    let server_only = al("Far", "Away", Some("1990"), None, tracks("Away", 2));
    let local_only = al("Near", "Home", None, None, tracks("Home", 2));
    let mut named_server = server("named", &named, None);
    named_server.mb_album_id = Some("mb-named".into());
    let cat = vec![server("both", &both, None), server("part", &part, None), named_server, server("away", &server_only, None)];
    let files = |lib: &Lib| {
        lib.files("Band/Both", &both, None);
        lib.files("Band/Part", &part, Some(&[2, 3]));
        lib.files("Duo/Named", &named, None);
        lib.files("Near/Home", &local_only, None);
    };
    let mut a = Lib::new("order-files-first");
    files(&a);
    a.scan();
    a.sync(cat.clone());
    a.reconcile();
    let mut b = Lib::new("order-server-first");
    b.started = a.started;
    b.sync(cat.clone());
    files(&b);
    b.scan();
    let r = b.reconcile();
    assert!(r.merged + r.attached > 0, "{r:?}");
    assert_eq!(b.reconcile(), remote::Reconciled::default(), "nothing left to do");
    scan_dump::assert_same(&a.shape(), &b.shape(), "files first vs server first");
    assert_eq!(a.rows(), b.rows());
    assert_eq!(
        a.albums(),
        [
            ("Away".to_owned(), "Far".to_owned(), 2, 0),
            ("Both".into(), "Band".into(), 4, 4),
            ("Home".into(), "Near".into(), 2, 2),
            ("Named".into(), "Duo".into(), 3, 3),
            ("Part".into(), "Band".into(), 5, 2),
        ]
    );
    // Dated alike: the files' albums by their files (a first import), the server's by the server.
    let sources = |l: &Lib| -> Vec<(String, Option<String>)> {
        let mut st = l.conn.prepare("SELECT title, added_source FROM albums ORDER BY title").unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
    };
    assert_eq!(sources(&a), sources(&b));
    assert_eq!(sources(&a)[0], ("Away".to_owned(), Some("server".to_owned())));
    // Every page reads the mixed library alike: server albums and tracks beside the files'.
    for lib in [&a, &b] {
        assert_eq!(query::shelf(&lib.conn, &ShelfQuery::RecentlyAdded, 10).unwrap().len(), 5);
        assert_eq!(query::shelf(&lib.conn, &ShelfQuery::Genre { name: "rock".into() }, 10).unwrap().iter().map(|a| a.title.as_str()).collect::<Vec<_>>(), ["Away"]);
        assert_eq!(query::search(&lib.conn, "away 2", 10).unwrap().tracks.len(), 1);
        let rules = library::smart::Smart::from_json(r#"{"v":1,"match":"all","rules":[{"field":"genre","op":"is","value":"Rock"}]}"#);
        let ids = library::smart::evaluate_ids(&lib.conn, &rules, None, library::smart::Ctx::new(2_000_000_000, 0)).unwrap().0;
        assert_eq!(ids.len(), 5, "the server's own tracks of Away and Part (the files say Local Genre)");
        let band = query::find_artist(&lib.conn, "Band").unwrap().unwrap();
        let (own, _) = query::artist_albums(&lib.conn, band.id).unwrap();
        assert_eq!(own.iter().map(|a| (a.title.as_str(), a.remote_only)).collect::<Vec<_>>(), [("Part", false), ("Both", false)], "newest first");
        let far = query::find_artist(&lib.conn, "Far").unwrap().unwrap();
        assert_eq!(query::artist_top_tracks(&lib.conn, far.id, 10).unwrap().len(), 2);
    }
}

/// A folder removed from the library: its files that the server also has stay as the server's;
/// the rest go; the server's own tracks are untouched. Disconnecting: the server's tracks go, the
/// files stay as they were before the server came.
#[test]
fn removing_a_folder_and_disconnecting() {
    let mut lib = Lib::new("forget");
    let a = al("Band", "Shared", Some("2001"), None, tracks("S", 3));
    let b = al("Band", "Mine", Some("2002"), None, tracks("M", 2));
    lib.files("Band/Shared", &a, None);
    lib.files("Band/Mine", &b, None);
    lib.scan();
    let before_server = lib.dump();
    lib.sync(vec![server("shared", &a, None), server("theirs", &al("Them", "Theirs", None, None, tracks("X", 2)), None)]);
    let t = query::track_by_remote(&lib.conn, "shared-1-1").unwrap().unwrap();
    query::record_play(&lib.conn, t.id).unwrap();
    let after_sync = lib.dump();
    let music = lib.music();
    library::scan::forget_root(&mut lib.conn, &music, &[]).unwrap();
    assert_eq!(remote::counts(&lib.conn).unwrap(), remote::Counts { local: 0, server: 5, both: 0 });
    let kept = query::track(&lib.conn, t.id).unwrap().unwrap();
    assert!(kept.is_remote());
    assert_eq!(query::play_count(&lib.conn, t.id).unwrap(), 1);
    assert_eq!(lib.one("SELECT COUNT(*) FROM albums WHERE title = 'Mine'"), 0);
    // The folder back: the files rejoin their rows.
    lib.scan();
    lib.reconcile();
    assert_eq!(remote::counts(&lib.conn).unwrap(), remote::Counts { local: 2, server: 2, both: 3 });
    assert_eq!(query::track(&lib.conn, t.id).unwrap().unwrap().path, t.path);
    let strip_dates = |d: Vec<(&'static str, String)>| -> Vec<(&'static str, String)> { d.into_iter().filter(|(w, _)| *w != "albums" && *w != "tracks").collect() };
    scan_dump::assert_same(&strip_dates(after_sync), &strip_dates(lib.dump()), "the folder back");
    // Disconnected: as before the server, plus the play.
    let removed = remote::disconnect(&mut lib.conn).unwrap();
    assert_eq!(removed, 2);
    assert!(!remote::connected(&lib.conn).unwrap());
    assert_eq!(remote::counts(&lib.conn).unwrap(), remote::Counts { local: 5, server: 0, both: 0 });
    let mut after = lib.dump();
    for (w, s) in &mut after {
        if *w == "plays" {
            *s = before_server.iter().find(|(x, _)| x == w).unwrap().1.clone();
        }
    }
    let strip = |d: Vec<(&'static str, String)>| -> Vec<(&'static str, String)> { d.into_iter().filter(|(w, _)| *w != "albums" && *w != "tracks").collect() };
    scan_dump::assert_same(&strip(before_server.clone()), &strip(after), "disconnected");
    assert_eq!(lib.albums(), [("Mine".to_owned(), "Band".to_owned(), 2, 2), ("Shared".into(), "Band".into(), 3, 3)]);
    for t in ["remote_server", "remote_albums", "remote_songs", "remote_pending"] {
        assert_eq!(lib.one(&format!("SELECT COUNT(*) FROM {t}")), 0, "{t}");
    }
    // Another server can now be connected; one can not while the first is.
    lib.sync(vec![server("theirs", &al("Them", "Theirs", None, None, tracks("X", 2)), None)]);
    let e = remote::sync(&mut lib.conn, "https://other/ (me)", &catalog(Vec::new()), &SyncOptions::default()).unwrap_err();
    assert!(matches!(e, remote::SyncError::OtherServer { .. }), "{e}");
}

/// Albums of the server downloaded, whole and in part: one album throughout, each track the row
/// it was (its plays, favourite and playlist place), whether the release id ties the two copies
/// or only their tags do. A sync after changes nothing; a song the server adds later joins the
/// album; the download removed, the tracks are the server's again, a large album included.
#[test]
fn a_downloaded_album_keeps_its_rows() {
    for (name, mb) in [("ids", Some("11111111-2222-3333-4444-555555555555")), ("tags", None)] {
        let mut lib = Lib::new(&format!("adopt-{name}"));
        let a = al("Band", "Kept", Some("2001"), mb, tracks("K", 30));
        let first: Vec<usize> = (1..=29).collect();
        lib.sync(vec![server("kept", &a, Some(&first)), server("other", &al("Band", "Other", Some("2003"), None, tracks("O", 2)), None)]);
        let rows = |lib: &Lib| -> Vec<(String, i64)> {
            let mut st = lib.conn.prepare("SELECT remote_id, id FROM tracks WHERE remote_id LIKE 'kept-%' ORDER BY track_no").unwrap();
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
        };
        let before = rows(&lib);
        query::record_play(&lib.conn, before[0].1).unwrap();
        lib.conn.execute("INSERT INTO favourite_tracks (track_id, added_at) VALUES (?1, 5)", [before[1].1]).unwrap();
        lib.conn.execute("INSERT INTO playlists (id, name, created_at) VALUES (1, 'P', 5)", []).unwrap();
        lib.conn.execute("INSERT INTO playlist_items (playlist_id, position, track_id) VALUES (1, 0, ?1)", [before[2].1]).unwrap();
        let download = |lib: &mut Lib, range: std::ops::RangeInclusive<usize>| {
            for i in range {
                lib.files("Band/Kept", &a, Some(&[i]));
                let file = lib.music().join("Band").join("Kept").join(format!("{i:02} K {i}.wav"));
                assert!(file.is_file());
                assert!(remote::adopt(&mut lib.conn, &format!("kept-1-{i}"), &file).unwrap());
            }
        };
        let after = |lib: &mut Lib, files: i64, all: i64, what: &str| {
            lib.scan();
            lib.reconcile();
            assert_eq!(lib.albums(), [("Kept".to_owned(), "Band".to_owned(), all, files), ("Other".into(), "Band".into(), 2, 0)], "{name}: {what}");
            assert_eq!(rows(lib)[..29], before[..], "{name}: {what}: the same rows");
            assert_eq!(query::play_count(&lib.conn, before[0].1).unwrap(), 1);
            assert_eq!(lib.one("SELECT COUNT(*) FROM favourite_tracks f JOIN tracks t ON t.id = f.track_id"), 1);
            assert_eq!(lib.one("SELECT COUNT(*) FROM playlist_items i JOIN tracks t ON t.id = i.track_id"), 1);
        };
        // Stopped after a few, then the rest.
        download(&mut lib, 1..=3);
        let again = lib.music().join("again.wav");
        assert!(!remote::adopt(&mut lib.conn, "kept-1-1", &again).unwrap(), "it has its file");
        after(&mut lib, 3, 29, "in part");
        download(&mut lib, 4..=29);
        after(&mut lib, 29, 29, "whole");
        assert_eq!(lib.one("SELECT COUNT(*) FROM tracks WHERE mtime = 0 AND path NOT LIKE 'navidrome:%'"), 0, "their tags were read");
        // The server's next sync, with one song more.
        let two = || server("other", &al("Band", "Other", Some("2003"), None, tracks("O", 2)), None);
        lib.sync(vec![server("kept", &a, Some(&first)), two()]);
        after(&mut lib, 29, 29, "synced again");
        lib.sync(vec![server("kept", &a, None), two()]);
        after(&mut lib, 29, 30, "a song added on the server");
        // Removed: more tracks than the missing-tracks guard lets a scan remove.
        std::fs::remove_dir_all(lib.music().join("Band")).unwrap();
        let ids: Vec<i64> = before.iter().map(|(_, id)| *id).collect();
        assert_eq!(library::scan::forget_tracks(&mut lib.conn, &ids).unwrap(), 29);
        lib.reconcile();
        after(&mut lib, 0, 30, "removed");
        // Downloaded again, then signed out: the files stay.
        download(&mut lib, 1..=29);
        after(&mut lib, 29, 30, "downloaded again");
        remote::disconnect(&mut lib.conn).unwrap();
        assert_eq!(lib.albums(), [("Kept".to_owned(), "Band".to_owned(), 29, 29)]);
        assert_eq!(query::play_count(&lib.conn, before[0].1).unwrap(), 1);
    }
}

/// Downloads whose tags say something else, from a server that gives no path: still one row each,
/// through scans, syncs that change the songs and files gone and back.
#[test]
fn a_download_is_its_song_whatever_its_tags() {
    let mut lib = Lib::new("adopt-odd");
    let a = al("Band", "Kept", Some("2001"), None, tracks("K", 4));
    let odd = al("Nobody", "Rip", Some("1990"), None, tracks("Zzz", 4));
    let kept = |plays: i64| {
        let mut s = server("kept", &a, None);
        for (i, s) in s.songs.iter_mut().enumerate() {
            (s.path, s.duration, s.play_count) = (None, 500.0 + 10.0 * i as f64, Some(plays));
        }
        s
    };
    lib.sync(vec![kept(0)]);
    let rows = |lib: &Lib| -> Vec<(String, i64)> {
        let mut st = lib.conn.prepare("SELECT remote_id, id FROM tracks ORDER BY id").unwrap();
        st.query_map([], |r| Ok((r.get::<_, Option<String>>(0)?.unwrap_or_default(), r.get(1)?))).unwrap().map(Result::unwrap).collect()
    };
    let before = rows(&lib);
    let file = |lib: &Lib, i: usize| lib.music().join("X").join(format!("{i:02} Zzz {i}.wav"));
    let check = |lib: &mut Lib, files: i64, what: &str| {
        lib.scan();
        lib.reconcile();
        assert_eq!(rows(lib), before, "{what}");
        assert_eq!(lib.one("SELECT COUNT(*) FROM albums"), 1, "{what}");
        assert_eq!(lib.one("SELECT COUNT(*) FROM tracks WHERE path NOT LIKE 'navidrome:%'"), files, "{what}");
    };
    for i in 1..=4 {
        lib.files("X", &odd, Some(&[i]));
        let f = file(&lib, i);
        assert!(remote::adopt(&mut lib.conn, &format!("kept-1-{i}"), &f).unwrap());
        check(&mut lib, i as i64, "one more");
    }
    lib.sync(vec![kept(0)]);
    check(&mut lib, 4, "synced");
    lib.sync(vec![kept(7)]);
    check(&mut lib, 4, "synced with every song changed");
    // Away, and back at the same place.
    let away = lib.music().with_file_name("away");
    std::fs::rename(lib.music().join("X"), &away).unwrap();
    check(&mut lib, 0, "files gone");
    std::fs::rename(&away, lib.music().join("X")).unwrap();
    lib.scan();
    lib.reconcile();
    assert_eq!(lib.one("SELECT COUNT(*) FROM tracks"), 4, "files back");
    assert_eq!(lib.one("SELECT COUNT(*) FROM albums"), 1, "files back");
}

/// Two songs of the server that lead to one file (the same album in two of its folders): the first
/// has the file, the other stays the server's, however often they are looked at.
#[test]
fn a_file_downloaded_is_one_songs() {
    let mut lib = Lib::new("adopt-twice");
    let a = al("Band", "Kept", Some("2001"), None, tracks("K", 1));
    let b = al("Nobody", "Rip", Some("1990"), None, tracks("Zzz", 1));
    let pathless = |id: &str, a: &Al, plays: i64| {
        let mut s = server(id, a, None);
        (s.songs[0].path, s.songs[0].play_count) = (None, Some(plays));
        s
    };
    lib.sync(vec![pathless("one", &a, 0), pathless("two", &b, 0)]);
    lib.files("Band/Kept", &a, None);
    let file = lib.music().join("Band").join("Kept").join("01 K 1.wav");
    assert!(remote::adopt(&mut lib.conn, "one-1-1", &file).unwrap());
    assert!(!remote::adopt(&mut lib.conn, "two-1-1", &file).unwrap());
    for plays in 1..=3 {
        lib.scan();
        lib.reconcile();
        assert_eq!(lib.one("SELECT COUNT(*) FROM tracks WHERE remote_id = 'one-1-1' AND path NOT LIKE 'navidrome:%'"), 1, "{plays}");
        assert_eq!(lib.one("SELECT COUNT(*) FROM tracks WHERE remote_id = 'two-1-1' AND path LIKE 'navidrome:%'"), 1, "{plays}");
        lib.sync(vec![pathless("one", &a, plays), pathless("two", &b, plays)]);
    }
}

/// The file a song is remembered to be downloaded to.
fn downloaded(lib: &Lib, song: &str) -> Option<String> {
    remote::song(&lib.conn, song).unwrap().unwrap().downloaded
}

/// A file the library has as a track of its own already: not a download by that alone, but the two
/// albums are matched again. `relink` says it is one, and they are one row.
#[test]
fn a_file_the_library_has_is_adopted_by_relinking() {
    let mut lib = Lib::new("adopt-held");
    let a = al("Band", "Kept", Some("2001"), None, tracks("K", 2));
    let odd = al("Nobody", "Rip", Some("1990"), None, tracks("Zzz", 2));
    let kept = || {
        let mut s = server("kept", &a, None);
        s.songs.iter_mut().for_each(|s| s.path = None);
        s
    };
    lib.sync(vec![kept()]);
    lib.files("X", &odd, None);
    lib.scan();
    lib.reconcile();
    assert_eq!(lib.one("SELECT COUNT(*) FROM tracks"), 4, "nothing says they are the same");
    let file = |i: usize| lib.music().join("X").join(format!("{i:02} Zzz {i}.wav"));
    let (first, second) = (file(1), file(2));
    assert!(!remote::adopt(&mut lib.conn, "kept-1-1", &first).unwrap());
    assert_eq!(downloaded(&lib, "kept-1-1"), None, "its row is not that file's");
    let links = [("kept-1-1", first.as_path()), ("kept-1-2", second.as_path()), ("not-there", second.as_path())];
    assert_eq!(remote::relink(&mut lib.conn, links).unwrap(), 1);
    lib.reconcile();
    assert_eq!((lib.one("SELECT COUNT(*) FROM tracks"), lib.one("SELECT COUNT(*) FROM albums")), (2, 1));
    assert_eq!(lib.one("SELECT COUNT(*) FROM tracks WHERE remote_id IS NOT NULL AND path NOT LIKE 'navidrome:%'"), 2);
    assert_eq!(remote::relink(&mut lib.conn, links).unwrap(), 0, "one by now");
    // Another song's file is not taken from it.
    remote::relink(&mut lib.conn, [("kept-1-2", first.as_path())]).unwrap();
    assert_eq!(downloaded(&lib, "kept-1-2").as_deref(), second.to_str());
}

/// A download removed is forgotten: another file put at its place later is not taken for the song.
/// One only missing (a drive away) is remembered.
#[test]
fn a_download_removed_is_forgotten() {
    let mut lib = Lib::new("adopt-forget");
    let a = al("Band", "Kept", Some("2001"), None, tracks("K", 1));
    let odd = al("Nobody", "Rip", Some("1990"), None, tracks("Zzz", 1));
    let mut s = server("kept", &a, None);
    s.songs[0].path = None;
    lib.sync(vec![s]);
    lib.files("X", &odd, None);
    let file = lib.music().join("X").join("01 Zzz 1.wav");
    assert!(remote::adopt(&mut lib.conn, "kept-1-1", &file).unwrap());
    lib.scan();
    assert_eq!(downloaded(&lib, "kept-1-1").as_deref(), file.to_str());
    assert!(library::scan::has_files_under(&lib.conn, &lib.music()).unwrap());
    let id = lib.one("SELECT id FROM tracks");
    std::fs::remove_file(&file).unwrap();
    library::scan::forget_tracks(&mut lib.conn, &[id]).unwrap();
    assert_eq!(downloaded(&lib, "kept-1-1"), None);
    assert!(!library::scan::has_files_under(&lib.conn, &lib.music()).unwrap());
    lib.files("X", &odd, None);
    lib.scan();
    lib.reconcile();
    assert_eq!(lib.one("SELECT COUNT(*) FROM tracks"), 2, "the user's own, a track of its own");
}

/// 50,000 server tracks (5,000 albums, a few hundred artists, a local library of 1,000 files
/// merged in): the sync writes in bounded transactions, in reasonable time; a second one writes
/// nothing.
#[test]
fn a_large_catalog_syncs_in_bounded_transactions() {
    let mut lib = Lib::new("large");
    // A local library to match against: 100 of the albums on disk (10 tracks each).
    let album = |i: usize| -> Al {
        let mut a = al(&format!("Artist {}", i % 400), &format!("Record {i}"), Some(&format!("{}", 1960 + i % 60)), None, tracks(&format!("Track {i}"), 10));
        a.genre = ["Rock", "Jazz", "Pop", "Folk", "Electronic"][i % 5].into();
        a
    };
    for i in (0..5000).step_by(50) {
        lib.files(&format!("A/{i}"), &album(i), None);
    }
    lib.scan();
    let albums: Vec<RemoteAlbum> = (0..5000).map(|i| server(&format!("al{i:05}"), &album(i), None)).collect();
    let t0 = std::time::Instant::now();
    let r = lib.sync(albums.clone());
    let first = t0.elapsed();
    assert_eq!((r.songs, r.attached, r.interrupted), (50_000, 1_000, false));
    assert_eq!(remote::counts(&lib.conn).unwrap(), remote::Counts { local: 0, server: 49_000, both: 1_000 });
    assert_eq!(lib.one("SELECT COUNT(*) FROM albums"), 5000);
    let t1 = std::time::Instant::now();
    let again = lib.sync(albums);
    let second = t1.elapsed();
    assert_eq!((again.changed_albums, again.changed_songs), (0, 0));
    eprintln!(
        "50,000-track catalog: first sync {:.2} s in {} transactions, the longest {:.0} ms; second sync {:.2} s, longest {:.0} ms",
        first.as_secs_f64(),
        r.batches,
        r.longest_write * 1000.0,
        second.as_secs_f64(),
        again.longest_write * 1000.0
    );
    assert!(r.batches >= 90, "{} transactions", r.batches);
    // Generous for a debug build on a busy machine; a release build is several times faster.
    assert!(r.longest_write < 2.0, "the longest transaction held the database {:.2} s", r.longest_write);
    assert!(first.as_secs_f64() < 240.0);
    // Pages read the mixed library.
    assert_eq!(query::shelf(&lib.conn, &ShelfQuery::Genre { name: "folk".into() }, 2000).unwrap().len(), 1000);
    assert_eq!(query::search(&lib.conn, "record 4321", 10).unwrap().albums.len(), 1);
}

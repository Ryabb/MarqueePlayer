//! Folder scan: walk the roots, read tags of new or changed files in parallel, and write
//! them to the database a batch of whole album folders at a time, each batch in its own
//! transaction, caching the art of the albums each batch made or changed as it goes (see
//! `batch.rs`, which says what a batch boundary must not change and why it does not). A first
//! scan reads folders as the walk finds them, so the first albums are in within seconds; a
//! scan that is stopped (quit, a crash, the drive gone) keeps every batch it wrote, and the
//! next one reads only the rest (`Report::resumed`).
//!
//! Incremental: files whose mtime and size are unchanged are not re-read. Files that
//! vanished are pruned, but only under roots that still exist, so an unplugged drive
//! does not wipe its play history, and only files known to be gone: a track under a
//! folder the walk could not read (a share's error, no permission), or whose path
//! cannot be looked at, is held instead (`Held::unreadable`; see `batch.rs`).
//!
//! Moves and renames keep a track's history. A track's identity is its path, and
//! plays, favourites and playlist entries hang off its row, so a file that vanished
//! and a file that appeared in the same scan are first matched up (`match_moves`): a
//! match re-points the existing row to the new path, keeping its id. A wrong match
//! would hand one track's history to another, so the rules are strict and a match
//! has to be the only candidate both ways; anything doubtful is left unmatched (the
//! old row is pruned and the new file comes in fresh, as before).
//!
//! Mass removal is held back. A root that still exists but where nearly every known
//! track has gone missing (a share mounted empty, a drive letter pointing at an empty
//! folder, a library mid-reorganisation) is not pruned: its tracks stay, and the
//! report names the root (`Report::held`), until a later scan finds them again or a
//! scan with `Options::confirm_removal` removes them. See `GUARD_*`.
//!
//! Partial scans: the folder watcher hands over what changed, and a scan of only those
//! folders (`Options::only`, from `scopes`) reads and matches only there. A file that
//! appears in them can still be a track moved from anywhere else: vanished tracks of
//! the same duration and numbers are looked up library-wide (one query per new file,
//! and a check that the old file is really gone) and matched by the same rules. A
//! partial scan never removes a track: if anything under its folders went missing and
//! is not a move, it is dropped and a full scan runs instead, so the prune and the
//! mass-removal guard always see the whole library. The start-up scan and Rescan are
//! full scans.
//!
//! Art is looked for again only when something that could change the answer changed:
//! the album's files, or (for an album without art) the contents of its folder, by the
//! folders' modification times (`albums.art_checked`). And once after the art cache's
//! format changes (`ArtCache::needs_upgrade`), every album's art is re-cached from its
//! source; an album whose new files could not be written keeps its old ones, and the
//! next scan tries it again.
//!
//! Technical details (format, bit depth, sample rate, bitrate, channels; `audio.rs`) are
//! read with the tags of every file the scan reads. Tracks from before they were kept
//! (schema 7) have none: a full scan fills them afterwards (`fill_details`), reading only
//! the files' properties and writing only those columns, a batch at a time. It is not a
//! re-read: nothing else of the track changes, its album and art are not looked at
//! again, and the files count as found as before, so "recently added", the art and the
//! mass-removal guard see nothing different.
//!
//! "Recently added" (`albums.added_at`) is stamped once, when an album is first seen,
//! and kept through rescans and retags. An album whose identity changes (a retag that
//! adds a MusicBrainz id, an untagged album's folder renamed or moved) comes back as a
//! new row; it takes over the date, and the favourite, of the album it replaces, so it
//! does not jump to the front of Recently added. See `inherit_album`. The albums of a
//! first import (an empty library) are dated by their files instead (`SyncCtx::dated`).

mod batch;
mod walk;

pub use batch::still_there;

// What a library is to its user, as text, for the batch tests (shared with tests/progressive.rs).
#[cfg(test)]
#[path = "../tests/support/scan_dump.rs"]
mod scan_dump;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

use crate::art::{self, ArtCache};
use crate::audio::AudioInfo;
use crate::db::{now, now_ms};
use crate::group;
use crate::names::{self, Credit};
use crate::relations::{self, Touched};
use crate::tags::{self, TrackTags};

/// What the scanner reads: every container Symphonia is built with here (Cargo.toml) and
/// lofty reads tags from. `.aac` is raw ADTS; `.m4b` an audiobook in MP4.
pub const AUDIO_EXTS: &[&str] = &["opus", "ogg", "oga", "flac", "mp3", "mp2", "wav", "aif", "aiff", "aifc", "aac", "m4a", "m4b", "mp4"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    /// Looking for files (`Progress::found`).
    #[default]
    Walking,
    /// Reading tags and writing the library a batch at a time (`done` of `total` files).
    Reading,
    /// The covers still to come once every file is read (`done` of `total` albums).
    Art,
    /// Reading the technical details of tracks scanned before they were kept.
    Details,
    /// Reading again the tags of tracks scanned by an earlier version (`fill_tags`).
    Tags,
}

/// How far a scan is, told from its thread a few times a second and at every batch written.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub phase: Phase,
    pub done: usize,
    pub total: usize,
    /// The walk is still going (a first scan reads as it finds): `total` may still grow.
    pub looking: bool,
    /// Audio files the walk has found so far.
    pub found: usize,
    /// Albums in the library, as of the last batch written.
    pub albums: usize,
    /// This scan picks up one that did not finish.
    pub resumed: bool,
    /// The file being read, or the folder being listed, the longest, once that has taken a
    /// while (a slow or stalled disk).
    pub waiting_on: Option<PathBuf>,
    /// How long since a file was last read, while some are still to read.
    pub idle: Duration,
    /// Bumped whenever the scan wrote to the library (a batch, covers): views look again.
    pub changes: usize,
    /// Batches written so far.
    pub batches: usize,
}

#[derive(Debug, Default)]
pub struct Report {
    pub files: usize,
    pub read: usize,
    pub removed: usize,
    /// Tracks whose file moved or was renamed, re-pointed to the new path.
    pub moved: usize,
    /// Missing tracks kept back: roots, by the mass-removal guard; folders that could not be
    /// read (`Held::unreadable`).
    pub held: Vec<Held>,
    pub albums_changed: usize,
    pub errors: Vec<(PathBuf, String)>,
    pub seconds: f64,
    /// A partial scan (`Options::only`) that stayed partial. It has nothing to say about
    /// the guard: `held` names only what it could not read, and nothing else held then
    /// means nothing.
    pub partial: bool,
    /// Tracks whose technical details were filled in (`fill_details`).
    pub details: usize,
    /// Tracks whose tags were read again for this version of the scanner (`fill_tags`).
    pub tags: usize,
    /// Stopped before the end (`Options::cancel`): what was written stays, the next scan reads
    /// the rest; nothing was removed.
    pub interrupted: bool,
    /// Stopped in the covers, after every file was read and written (and the prune done): the
    /// albums whose art was not looked at yet are looked at by the next scan. Not finished, for
    /// all that: the app offers Resume, as for `interrupted`.
    pub covers_cut: bool,
    /// Picked up a scan that had not finished.
    pub resumed: bool,
    /// Transactions the scan wrote the library in.
    pub batches: usize,
    /// The longest of them, in seconds: how long a write of the app's own (a play counted, a
    /// favourite) could have waited for one.
    pub longest_write: f64,
}

/// Where missing tracks were kept in the library: a root the guard held, or a folder (or a
/// file) that could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    pub root: PathBuf,
    /// Tracks under it that this scan did not find.
    pub missing: usize,
    /// Tracks under it before the scan.
    pub known: usize,
    /// `root` could not be read (the error): its tracks were not seen rather than found gone.
    /// They stay until it reads again; `Options::confirm_removal` does not remove them.
    /// `None`: the mass-removal guard.
    pub unreadable: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Remove missing tracks even where the mass-removal guard would keep them (the
    /// user confirmed it).
    pub confirm_removal: bool,
    /// Scan only these folders and what is below them (see `scopes`), not every root.
    /// Never removes a track: becomes a full scan instead (see the module doc).
    pub only: Option<Vec<PathBuf>>,
    /// Set to stop the scan: what is read is written, nothing more is read, nothing is removed,
    /// and the next scan picks up from there.
    pub cancel: Option<Arc<AtomicBool>>,
    /// Tests: write a batch exactly when this many files are ready (whole folders), never by
    /// time, and read no further ahead than the batch being formed.
    pub batch_files: Option<usize>,
    /// A slow disk, simulated: every folder listed and file opened takes this much longer, one
    /// at a time (default: `MP_SLOW_DISK_MS`, else none).
    pub slow_disk: Option<Duration>,
}

/// Most folders a partial scan takes; more changed than that, and a full scan is
/// about as quick.
const MAX_SCOPES: usize = 64;

/// The folders to scan for these changed paths (from the folder watcher): a changed
/// file's folder, a changed (or vanished) folder itself; nested ones folded into their
/// parent, paths outside the library dropped. `None` when only a full scan will do: a
/// root itself changed, or too many folders did.
pub fn scopes(changed: &[PathBuf], roots: &[PathBuf]) -> Option<Vec<PathBuf>> {
    let roots = &outermost(roots);
    let mut dirs: Vec<PathBuf> = Vec::new();
    for p in changed {
        // A path that is gone may have been a file or a folder: its extension says
        // which it was when it is audio or an image; otherwise it is taken as a folder
        // (scanning a folder that does not exist finds only what went missing in it).
        let dir = if is_audio(p) || art::is_image(p) || p.is_file() { p.parent()?.to_path_buf() } else { p.clone() };
        let Some(root) = roots.iter().find(|r| within(&dir, r)) else { continue };
        if within(root, &dir) {
            return None;
        }
        dirs.push(dir);
    }
    // Sorted, a folder comes before everything inside it (whatever their letter case, where the
    // system ignores it).
    dirs.sort();
    dirs.dedup();
    if FOLDS_CASE {
        dirs.sort_by_cached_key(|d| PathBuf::from(path_key(d)));
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for d in dirs {
        if !out.iter().any(|o| within(&d, o)) {
            if out.len() == MAX_SCOPES {
                return None;
            }
            out.push(d);
        }
    }
    Some(out)
}

/// The mass-removal guard holds a root's missing tracks when at least this many are
/// missing...
pub const GUARD_MIN_MISSING: usize = 25;
/// ...and fewer than 1 in `GUARD_FOUND_RATIO` of the root's known tracks were found.
/// Deleting a few albums, or even most of a library, prunes as usual; only a root that
/// comes back (nearly) empty is held.
pub const GUARD_FOUND_RATIO: usize = 10;

/// A vanished track (or a new file), as `match_moves` compares them.
#[derive(Clone, Debug)]
struct Candidate {
    path: String,
    title: String,
    artist: String,
    album: String,
    disc_no: Option<i64>,
    track_no: Option<i64>,
    duration: f64,
    size: i64,
}

impl Candidate {
    fn file_name(&self) -> String {
        Path::new(&self.path).file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default()
    }
}

fn same_text(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// Durations agree within 50 ms. Retagging does not touch the audio, and moving does
/// not touch anything, so the same file reads the same duration.
fn same_duration(a: f64, b: f64) -> bool {
    a > 0.0 && b > 0.0 && (a - b).abs() <= 0.05
}

/// Whether `new` can be the file `old` was, moved or renamed (and perhaps retagged).
/// Always: the same duration, title, and disc and track numbers. Then one of: the
/// same size (the file itself is unchanged, only its path), the same file name (a
/// retag plus a move into another folder), or the same artist and album (renamed and
/// retagged, as a tagger's "rename files" does).
fn could_be(old: &Candidate, new: &Candidate) -> bool {
    if !same_duration(old.duration, new.duration)
        || !same_text(&old.title, &new.title)
        || old.disc_no != new.disc_no
        || old.track_no != new.track_no
    {
        return false;
    }
    old.size == new.size
        || old.file_name() == new.file_name()
        || (same_text(&old.artist, &new.artist) && same_text(&old.album, &new.album))
}

/// Pair vanished tracks (`old`, by track id) with new files (`new`) that are the same
/// file moved or renamed. Returns new path index -> old index.
///
/// First, on Windows and macOS, a path that differs only in letter case is the same file
/// (`FOLDS_CASE`: a folder renamed "old" -> "Old"). Then `could_be`, and
/// only where the pairing is unique both ways: two vanished tracks that both fit one
/// new file, or one vanished track that fits two new files, match nothing.
fn match_moves(old: &[Candidate], new: &[Candidate]) -> HashMap<usize, usize> {
    let mut out: HashMap<usize, usize> = HashMap::new();
    let mut old_taken = vec![false; old.len()];
    if FOLDS_CASE {
        let mut by_path: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, o) in old.iter().enumerate() {
            by_path.entry(o.path.to_lowercase()).or_default().push(i);
        }
        let mut new_by_path: HashMap<String, Vec<usize>> = HashMap::new();
        for (j, n) in new.iter().enumerate() {
            new_by_path.entry(n.path.to_lowercase()).or_default().push(j);
        }
        for (k, js) in &new_by_path {
            if let (Some(is), [j]) = (by_path.get(k), js.as_slice())
                && let [i] = is.as_slice()
            {
                out.insert(*j, *i);
                old_taken[*i] = true;
            }
        }
    }
    // Compare only within the same title and numbers (all required by `could_be`).
    type Bucket = (String, Option<i64>, Option<i64>);
    let bucket = |c: &Candidate| -> Bucket { (c.title.trim().to_lowercase(), c.disc_no, c.track_no) };
    let mut old_by: HashMap<Bucket, Vec<usize>> = HashMap::new();
    for (i, o) in old.iter().enumerate().filter(|(i, _)| !old_taken[*i]) {
        old_by.entry(bucket(o)).or_default().push(i);
    }
    let mut fits_new: HashMap<usize, Vec<usize>> = HashMap::new(); // new -> olds
    let mut fits_old: HashMap<usize, Vec<usize>> = HashMap::new(); // old -> news
    for (j, n) in new.iter().enumerate().filter(|(j, _)| !out.contains_key(j)) {
        for &i in old_by.get(&bucket(n)).map(Vec::as_slice).unwrap_or(&[]) {
            if could_be(&old[i], n) {
                fits_new.entry(j).or_default().push(i);
                fits_old.entry(i).or_default().push(j);
            }
        }
    }
    for (j, is) in fits_new {
        if let [i] = is.as_slice()
            && fits_old.get(i).is_some_and(|js| js.len() == 1)
        {
            out.insert(j, *i);
        }
    }
    out
}

pub(crate) struct FileInfo {
    path: PathBuf,
    mtime: i64,
    size: i64,
    /// The earliest the file is known to have been on disk (its creation, or its last change
    /// when earlier), Unix milliseconds: a first import's albums are dated by it.
    born: i64,
}

pub fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// A folder named for one disc of an album: "CD1", "Disc 2", "disk 3", "CD 1", "Disc_02",
/// "Disc 1 - The Early Years". Not "CDs", "Discovery" or "Disco 2000".
fn is_disc_dir(name: &str) -> bool {
    let n = name.to_lowercase();
    let Some(rest) = ["disc", "disk", "cd"].iter().find_map(|p| n.strip_prefix(p)) else { return false };
    let rest = rest.trim_start_matches([' ', '_', '-', '.']);
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    (1..=3).contains(&digits) && rest[digits..].chars().next().is_none_or(|c| matches!(c, ' ' | '-' | '_' | '.' | '(' | '['))
}

/// A folder named for one disc beside its siblings: "Live CD1", "Live (Disc 2)", "Live - CD
/// 3", "Live [CD2]" give "Live". The disc marker must follow a space, a hyphen, an
/// underscore or a bracket.
fn sibling_disc_stem(name: &str) -> Option<&str> {
    let n = name.trim_end();
    let s = n.strip_suffix([')', ']']).unwrap_or(n);
    let digits = s.bytes().rev().take_while(u8::is_ascii_digit).count();
    if !(1..=2).contains(&digits) {
        return None;
    }
    let s = s[..s.len() - digits].trim_end_matches([' ', '_', '-', '.']);
    let lower = s.to_ascii_lowercase();
    let marker = ["disc", "disk", "cd"].iter().find(|m| lower.ends_with(*m))?;
    let before = &s[..s.len() - marker.len()];
    if !before.ends_with([' ', '_', '-', '(', '[']) {
        return None;
    }
    let stem = before.trim_end_matches([' ', '_', '-', '(', '[']);
    (!stem.is_empty()).then_some(stem)
}

/// Folder that represents the album: the file's folder, or its parent when the file
/// sits in a "CD1" / "Disc 2" style subfolder. A real folder (the album's art is looked
/// for there, Explorer shows it).
pub fn album_folder(file: &Path) -> PathBuf {
    let dir = file.parent().unwrap_or(Path::new(""));
    let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if is_disc_dir(name) { dir.parent().unwrap_or(dir).to_path_buf() } else { dir.to_path_buf() }
}

/// The folder a track's album is grouped by (`group`): `album_folder`, and for a folder
/// named for its disc beside its siblings ("Live CD1" and "Live CD2") the name without the
/// disc ("Live"), so the discs are one album. Not necessarily a real folder.
pub fn group_folder(file: &Path) -> PathBuf {
    let folder = album_folder(file);
    if folder.as_path() == file.parent().unwrap_or(Path::new(""))
        && let Some(stem) = folder.file_name().and_then(|n| n.to_str()).and_then(sibling_disc_stem)
    {
        return folder.with_file_name(stem);
    }
    folder
}

/// Scan `roots` into the database. `progress` is called from the scanning thread.
pub fn scan(
    conn: &mut Connection,
    art: &ArtCache,
    roots: &[PathBuf],
    progress: &(dyn Fn(Progress) + Sync),
) -> rusqlite::Result<Report> {
    scan_with(conn, art, roots, Options::default(), progress)
}

/// The root (of `live_roots`) a path is under, if any.
fn root_of(path: &str, live_roots: &[PathBuf]) -> Option<usize> {
    live_roots.iter().position(|r| Path::new(path).starts_with(r))
}

/// Paths that differ only in letter case name the same file: NTFS on Windows, and APFS and
/// HFS+ as macOS formats them by default (case-insensitive, case-preserving). There a folder
/// renamed only in letter case is still found under its old spelling, so a vanished track and
/// a new file whose paths differ only so are the same file moved (`match_moves`), and a
/// partial scan of such a folder hands over to a full one (`batch::spelled_otherwise`). A
/// case-sensitive volume on macOS (an option when formatting) is taken as the others are.
pub(crate) const FOLDS_CASE: bool = cfg!(any(windows, target_os = "macos"));

/// What tells one path from another: letter case and Unicode form aside where the file system
/// ignores them (`FOLDS_CASE`), with either slash on Windows; elsewhere the path as it is.
pub fn path_key(path: &Path) -> String {
    let s = path.to_string_lossy();
    if !FOLDS_CASE {
        return s.into_owned();
    }
    let s = names::nfc(&s).to_lowercase();
    if cfg!(windows) { s.replace('/', "\\") } else { s }
}

/// Whether `path` is `folder` or under it, by whole names (as `path_key` compares them).
pub fn within(path: &Path, folder: &Path) -> bool {
    if FOLDS_CASE { Path::new(&path_key(path)).starts_with(path_key(folder)) } else { path.starts_with(folder) }
}

/// `path` (there, under `folder`) spelled as the disk has it, as a scan of `folder` finds it:
/// "ann/night" where the folder "Ann" was there already. As given when a symbolic link leads
/// elsewhere on the way.
pub fn as_on_disk(path: &Path, folder: &Path) -> PathBuf {
    let real = || -> Option<PathBuf> {
        let (p, f) = (std::fs::canonicalize(path).ok()?, std::fs::canonicalize(folder).ok()?);
        let (found, given) = (p.strip_prefix(&f).ok()?, path.strip_prefix(folder).ok()?);
        let names = |p: &Path| p.iter().map(|n| names::norm(&n.to_string_lossy())).collect::<Vec<_>>();
        (names(found) == names(given)).then(|| folder.join(found))
    };
    real().unwrap_or_else(|| path.to_path_buf())
}

/// Whether the library has a track whose file is under `folder`.
pub fn has_files_under(conn: &Connection, folder: &Path) -> rusqlite::Result<bool> {
    let mut st = conn.prepare("SELECT path FROM tracks WHERE path NOT LIKE 'navidrome:%'")?;
    let mut rows = st.query([])?;
    while let Some(r) = rows.next()? {
        if within(Path::new(&r.get::<_, String>(0)?), folder) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The library folders without the ones inside another (or the same twice): a folder inside
/// another is part of it, its files walked, watched and stored once, as the outer one's.
pub fn outermost(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for (i, r) in roots.iter().enumerate() {
        // Inside another; of two that are the same, the first is kept.
        let inside = roots.iter().enumerate().any(|(j, o)| j != i && within(r, o) && (j < i || !within(o, r)));
        if !inside {
            out.push(r.clone());
        }
    }
    out
}

/// `scan`, with options.
pub fn scan_with(
    conn: &mut Connection,
    art: &ArtCache,
    roots: &[PathBuf],
    opts: Options,
    progress: &(dyn Fn(Progress) + Sync),
) -> rusqlite::Result<Report> {
    let started = Instant::now();
    let roots = &outermost(roots);
    match batch::run(conn, art, roots, &opts, progress)? {
        Some(report) => Ok(report),
        // A partial scan that found something gone for good: everything, with the guard.
        None => {
            let full = Options { only: None, ..opts };
            let mut r = scan_with(conn, art, roots, full, progress)?;
            r.seconds = started.elapsed().as_secs_f64();
            Ok(r)
        }
    }
}

/// The first track of an album with a file, in album order: where embedded art is looked for.
/// An album only a server has has none (its cover is the server's: `albums.remote_art`).
const FIRST_TRACK: &str =
    "(SELECT path FROM tracks t WHERE t.album_id = a.id AND t.path NOT LIKE 'navidrome:%' ORDER BY COALESCE(t.disc_no, 1), t.track_no, t.path LIMIT 1)";

/// Cache the art of albums `ids` (`upgrade`: albums only re-cached for a new cache format,
/// with their art as it was). Returns the errors and how many albums were looked at.
#[allow(clippy::type_complexity)]
fn make_art(
    conn: &mut Connection,
    art: &ArtCache,
    ids: &HashSet<i64>,
    upgrade: &HashMap<i64, String>,
    workers: usize,
    progress: &(dyn Fn(Progress) + Sync),
    disk: &walk::Disk,
) -> rusqlite::Result<(Vec<(PathBuf, String)>, usize)> {
    // (album, folder, first track, folder fingerprint before looking)
    let mut jobs: Vec<(i64, PathBuf, PathBuf, String)> = Vec::new();
    {
        let mut st = conn.prepare(&format!("SELECT a.folder, {FIRST_TRACK} FROM albums a WHERE a.id = ?1"))?;
        for &id in ids {
            if let Some((folder, track)) = st
                .query_row([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)))
                .optional()?
                && let Some(track) = track
            {
                let (folder, track) = (PathBuf::from(folder), PathBuf::from(track));
                let stamp = art_fingerprint(&folder, &track);
                jobs.push((id, folder, track, stamp));
            }
        }
    }
    let total = jobs.len();
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let arts: Mutex<Vec<(i64, Cover)>> = Mutex::new(Vec::new());
    let art_errors: Mutex<Vec<(PathBuf, String)>> = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                crate::background_thread();
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= total {
                        break;
                    }
                    let (id, folder, track, _) = &jobs[i];
                    // A panic decoding one cover (the image decoder) leaves that album
                    // without art and is reported; the scan goes on.
                    let stem = match guarded(|| Ok(album_art_on(art, folder, track, disk))) {
                        Ok(stem) => stem,
                        Err(e) => {
                            art_errors.lock().unwrap_or_else(|e| e.into_inner()).push((track.clone(), e));
                            Cover::Missing
                        }
                    };
                    arts.lock().unwrap_or_else(|e| e.into_inner()).push((*id, stem));
                    let d = done.fetch_add(1, Ordering::Relaxed) + 1;
                    if d.is_multiple_of(16) || d == total {
                        progress(Progress { phase: Phase::Art, done: d, total, ..Default::default() });
                    }
                }
            });
        }
    });
    let art_errors = art_errors.into_inner().unwrap_or_else(|e| e.into_inner());
    let stamps: HashMap<i64, &String> = jobs.iter().map(|(id, _, _, stamp)| (*id, stamp)).collect();
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    {
        let mut set_art = tx.prepare_cached("UPDATE albums SET art=?2, art_checked=?3 WHERE id=?1")?;
        for (id, stem) in arts.into_inner().unwrap_or_else(|e| e.into_inner()) {
            match (stem, upgrade.get(&id)) {
                // Only re-caching, and the source is gone or unreadable now: keep the
                // art as cached (lower quality beats none), and do not try it again.
                (Cover::Missing, Some(old)) => art.mark_current(old),
                // Only re-caching, and the new files could not be written: the art stays
                // as cached, not marked current, for the next scan to try again.
                (Cover::Failed, Some(_)) => {}
                // No art: remember the folders as they were, to look again only when
                // they change.
                (Cover::Missing | Cover::Failed, None) => {
                    set_art.execute(params![id, Option::<String>::None, stamps.get(&id)])?;
                }
                (Cover::Cached(stem), _) => {
                    set_art.execute(params![id, stem, Option::<String>::None])?;
                }
            }
        }
    }
    tx.commit()?;
    Ok((art_errors, total))
}

/// The scanner's tag reading version (`tracks.tags_read`). Tracks read by an earlier one
/// (0: before schema 8) are read again by the next full scan (`fill_tags`), and their
/// folders regrouped. 9: "feat." with no space after it, full-width brackets
/// (`names::featured`); a folder's titled tracks without an album artist are one album
/// whatever their numbers (`group`). 10: every release type, not only the first ("album;
/// live").
pub const TAGS_VERSION: i64 = 10;

/// Tracks read per transaction by `fill_tags`, whole folders at a time.
const TAGS_BATCH: usize = 384;

/// Read again the tags of tracks scanned before this version of the scanner
/// (`tags_read < TAGS_VERSION`), to take in what earlier versions did not keep: several
/// artists and genres, MusicBrainz artist ids, the compilation flag, each track's own album
/// fields. Only files found where they were (`present`), unchanged since (a changed file
/// was read in full by the scan already). The rows are updated in place (ids, plays,
/// favourites, playlists and "added" dates stay), a batch of whole folders at a
/// time, each in its own transaction, so a quit keeps what was done; the albums of each
/// batch are regrouped by the rules of `group` and keep their dates and favourites when
/// they change identity (`sync`). Only albums that are new or whose tracks changed get
/// their art looked at again. A file that cannot be read keeps its row and is not tried
/// again until it changes. Returns how many tracks were read.
#[allow(clippy::too_many_arguments)]
fn fill_tags(
    conn: &mut Connection,
    by_path: &HashMap<String, (i64, i64)>,
    art: &ArtCache,
    workers: usize,
    progress: &(dyn Fn(Progress) + Sync),
    report: &mut Report,
    cancel: &AtomicBool,
    disk: &walk::Disk,
) -> rusqlite::Result<usize> {
    // (folder, id, path, album), folder by folder.
    let mut todo: Vec<(String, i64, String, i64)> = {
        let mut st = conn.prepare(
            "SELECT COALESCE(g.group_folder, ''), t.id, t.path, t.album_id FROM tracks t LEFT JOIN track_tags g ON g.track_id = t.id
             WHERE t.tags_read < ?1",
        )?;
        st.query_map([TAGS_VERSION], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .filter_map(Result::ok)
            .filter(|(_, _, path, _): &(String, i64, String, i64)| by_path.contains_key(path))
            .collect()
    };
    let total = todo.len();
    if total == 0 {
        return Ok(0);
    }
    todo.sort();
    log::info!("scan: reading again the tags of {total} tracks scanned by an earlier version");
    let started = Instant::now();
    let mut done = 0;
    let mut at = 0;
    while at < todo.len() {
        // Whole folders: a batch ends where a folder ends, past TAGS_BATCH tracks.
        let mut end = (at + TAGS_BATCH).min(todo.len());
        while end < todo.len() && todo[end].0 == todo[end - 1].0 {
            end += 1;
        }
        let batch = &todo[at..end];
        at = end;
        if cancel.load(Ordering::Relaxed) {
            report.interrupted = true;
            break;
        }
        progress(Progress { phase: Phase::Tags, done, total, ..Default::default() });
        let next = AtomicUsize::new(0);
        let read: Mutex<Vec<(usize, Result<TrackTags, String>)>> = Mutex::new(Vec::with_capacity(batch.len()));
        std::thread::scope(|s| {
            for _ in 0..workers.min(batch.len()) {
                s.spawn(|| {
                    crate::background_thread();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some((_, _, path, _)) = batch.get(i) else { break };
                        let r = guarded(|| {
                            disk.wait();
                            tags::read(Path::new(path), false).map(|(t, _)| t)
                        });
                        read.lock().unwrap_or_else(|e| e.into_inner()).push((i, r));
                    }
                });
            }
        });
        let mut fresh = Vec::new();
        let mut failed = Vec::new();
        let mut read = read.into_inner().unwrap_or_else(|e| e.into_inner());
        read.sort_by_key(|(i, _)| *i);
        for (i, r) in read {
            let (_, id, path, album) = &batch[i];
            match r {
                Ok(tags) => {
                    let (mtime, size) = by_path[path];
                    fresh.push(Fresh { path: PathBuf::from(path), mtime, size, born: 0, tags, row: Some((*id, *album)) });
                }
                Err(e) => {
                    log::debug!("tags of {path}: {e}");
                    failed.push(*id);
                }
            }
        }
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let synced = sync(&tx, fresh, &[], &SyncCtx::default())?;
        {
            let mut mark = tx.prepare_cached("UPDATE tracks SET tags_read = ?2 WHERE id = ?1")?;
            for id in failed {
                mark.execute(params![id, TAGS_VERSION])?;
            }
        }
        tx.commit()?;
        if !synced.regrouped.is_empty() {
            report.errors.extend(make_art(conn, art, &synced.regrouped, &HashMap::new(), workers, progress, disk)?.0);
        }
        done += batch.len();
    }
    progress(Progress { phase: Phase::Tags, done, total, ..Default::default() });
    log::info!("scan: tags of {done} tracks read again in {:.1} s", started.elapsed().as_secs_f64());
    Ok(done)
}

/// Tracks read per transaction by `fill_details`: a quit or a crash keeps what was done.
const DETAILS_BATCH: usize = 256;

/// Read the technical details of tracks that have none yet (`codec IS NULL`: scanned
/// before schema 7) and write only those columns. The files are read in parallel, one
/// batch at a time, each batch in its own transaction; a file that cannot be read gets
/// `codec = ''` (read, not known), so it is not tried again until it changes (a change
/// re-reads it in full anyway). Returns how many tracks were filled.
fn fill_details(
    conn: &mut Connection,
    present: &HashMap<String, (i64, i64)>,
    workers: usize,
    progress: &(dyn Fn(Progress) + Sync),
    cancel: &AtomicBool,
    disk: &walk::Disk,
) -> rusqlite::Result<usize> {
    let todo: Vec<(i64, String)> = {
        let mut st = conn.prepare("SELECT id, path FROM tracks WHERE codec IS NULL ORDER BY id")?;
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .filter_map(Result::ok)
            .filter(|(_, path): &(i64, String)| present.contains_key(path))
            .collect()
    };
    let total = todo.len();
    if total == 0 {
        return Ok(0);
    }
    log::info!("scan: reading the details of {total} tracks scanned before they were kept");
    let started = Instant::now();
    let mut done = 0;
    for batch in todo.chunks(DETAILS_BATCH) {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        progress(Progress { phase: Phase::Details, done, total, ..Default::default() });
        let next = AtomicUsize::new(0);
        let read: Mutex<Vec<(i64, AudioInfo)>> = Mutex::new(Vec::with_capacity(batch.len()));
        std::thread::scope(|s| {
            for _ in 0..workers.min(batch.len()) {
                s.spawn(|| {
                    crate::background_thread();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some((id, path)) = batch.get(i) else { break };
                        let info = match guarded(|| {
                            disk.wait();
                            tags::read_audio(Path::new(path))
                        }) {
                            Ok(info) => info,
                            Err(e) => {
                                log::debug!("details of {path}: {e}");
                                AudioInfo::default()
                            }
                        };
                        read.lock().unwrap_or_else(|e| e.into_inner()).push((*id, info));
                    }
                });
            }
        });
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        {
            // `codec IS NULL`: a row a scan wrote meanwhile (none can: scans run one at a
            // time) would not be overwritten.
            let mut set = tx.prepare_cached(
                "UPDATE tracks SET codec=?2, sample_rate=?3, bit_depth=?4, bitrate=?5, channels=?6
                 WHERE id=?1 AND codec IS NULL",
            )?;
            for (id, a) in read.into_inner().unwrap_or_else(|e| e.into_inner()) {
                set.execute(params![id, a.codec.name(), a.sample_rate, a.bit_depth, a.bitrate, a.channels])?;
            }
        }
        tx.commit()?;
        done += batch.len();
    }
    progress(Progress { phase: Phase::Details, done, total, ..Default::default() });
    log::info!("scan: details of {done} tracks read in {:.1} s", started.elapsed().as_secs_f64());
    Ok(done)
}

/// The modification times of an album's folders (the first track's, and the album
/// folder when that is its parent): they change when a file is added, removed or
/// renamed in them, which is when an album without art may have gained some.
fn art_fingerprint(folder: &Path, first_track: &Path) -> String {
    let stamp = |dir: &Path| {
        std::fs::metadata(dir)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or_else(|| "-".to_owned(), |d| d.as_nanos().to_string())
    };
    let track_dir = first_track.parent().unwrap_or(folder);
    if track_dir == folder { stamp(folder) } else { format!("{}|{}", stamp(track_dir), stamp(folder)) }
}

/// Run `f`, turning a panic inside it into an error ("panicked: ..."), so one bad file
/// cannot take a scan worker, and with it the whole scan, down.
pub(crate) fn guarded<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    crate::guard::catching(f).unwrap_or_else(|what| Err(format!("panicked: {what}")))
}

/// The album artist one track alone would give its album: ALBUMARTIST, else the track's
/// artist, else "Unknown Artist" (the album's is worked out from all its tracks:
/// `album_values`).
pub fn album_artist_of(t: &TrackTags) -> String {
    t.album_artist.clone().or_else(|| t.artist.clone()).unwrap_or_else(|| UNKNOWN_ARTIST.to_owned())
}

/// Track title, track artist and album title as stored, with their fallbacks: the file
/// name for a missing title (`tags::read` already took a title from it when it could),
/// the album artist for a missing artist, the album folder's name for a missing album.
pub fn display_names(t: &TrackTags, path: &Path) -> (String, String, String) {
    let title = t
        .title
        .clone()
        .unwrap_or_else(|| path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
    let artist = t.artist.clone().unwrap_or_else(|| album_artist_of(t));
    let album = t.album.clone().unwrap_or_else(|| {
        album_folder(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    });
    (title, artist, album)
}

/// A file read by this scan, to be written by `sync`.
struct Fresh {
    path: PathBuf,
    mtime: i64,
    size: i64,
    /// `FileInfo::born` (0: not known).
    born: i64,
    tags: TrackTags,
    /// Its row: a known path, or a vanished track re-pointed here; and the album it was in.
    row: Option<(i64, i64)>,
}

/// What `sync` changed.
#[derive(Debug, Default)]
struct Synced {
    /// Albums with a track read again or gone: their art is looked at again.
    changed: HashSet<i64>,
    /// Albums that are new, or whose set of tracks changed (a track came or left).
    regrouped: HashSet<i64>,
    /// Albums made of new files alone (no track came from another album): an album emptied
    /// later in the same scan with the same artist and title passes its date on to one
    /// (`SyncCtx::earlier`), as within one `sync`.
    created: HashSet<i64>,
    /// With `SyncCtx::defer_settle`: the artists and genres whose names are still to be
    /// worked out from their credits (`relations::settle_artists_and_genres`).
    unsettled: Touched,
}

/// What `sync` is to know beyond the files.
#[derive(Default)]
struct SyncCtx<'a> {
    /// A first import (an empty library, or the rest of one that was stopped): an album new
    /// to the library is dated by its files, the earliest any of its files is known to have
    /// been on disk (`FileInfo::born`; never later than now), `added_source` "files". So
    /// "Recently added" after a first import shows what was added to the collection last,
    /// not the order the scan happened to read it in, and the same whether the import was
    /// interrupted or not: the date is the earliest over all its tracks, whichever batch
    /// each came in. Once the import is over, dates never change again (except by `inherit`).
    dated: bool,
    /// The albums earlier batches of this scan made of new files alone: the albums emptied by
    /// the end of the scan (its removals) pass their date and favourite on to one of them of
    /// the same artist and title, as when it all was one transaction.
    earlier: Option<&'a HashSet<i64>>,
    /// Leave the touched artists' and genres' names to the caller (`Synced::unsettled`): a
    /// scan in batches settles them in short transactions of their own, and at its end.
    defer_settle: bool,
}

/// What grouping needs of a track, from its tags.
fn member_of(t: &TrackTags, path: &Path) -> group::Member {
    group::Member {
        folder: group_folder(path).to_string_lossy().to_lowercase(),
        album: t.album.clone(),
        album_artist: t.album_artist.clone(),
        main_artist: t.artists.iter().find(|c| !c.featured).map(|c| c.name.clone()),
        compilation: t.compilation,
        disc: t.disc_no,
        track: t.track_no,
        mb_album: t.mb_album_id.clone(),
    }
}

/// The album key a track would have on its own (its group being only itself), for the
/// metadata viewer: `group` decides with all of a folder's tracks.
pub fn album_key(t: &TrackTags, path: &Path) -> String {
    group::keys(&[member_of(t, path)]).remove(0)
}

/// Write the files read (`fresh`) and delete `gone` (track id, album id), then regroup
/// every track of the folders they were and are in (`group::keys`), so an album is decided
/// with all its tracks, whatever was read. Albums that appear take over the "added" date
/// and the favourite of the albums their tracks came from; an album that disappears into
/// another passes them on (`inherit`). Every album touched has its values worked out again
/// from all its tracks (`album_values`), and artists and genres are settled
/// (`relations::resolve`).
fn sync(tx: &Connection, fresh: Vec<Fresh>, gone: &[(i64, i64)], ctx: &SyncCtx) -> rusqlite::Result<Synced> {
    let now = now();
    let now_ms = now_ms();
    let mut out = Synced::default();
    let mut touched = Touched::default();
    // The folders to regroup, and the albums whose values to work out again.
    let mut folders: HashSet<String> = HashSet::new();
    let mut albums: HashSet<i64> = HashSet::new();
    let mut skip: HashSet<i64> = HashSet::new();
    {
        let mut folder_of = tx.prepare_cached("SELECT group_folder FROM track_tags WHERE track_id = ?1")?;
        let mut old = |id: i64, folders: &mut HashSet<String>| -> rusqlite::Result<()> {
            if let Some(Some(f)) = folder_of.query_row([id], |r| r.get::<_, Option<String>>(0)).optional()? {
                folders.insert(f);
            }
            Ok(())
        };
        for f in &fresh {
            folders.insert(group_folder(&f.path).to_string_lossy().to_lowercase());
            if let Some((id, album)) = f.row {
                old(id, &mut folders)?;
                skip.insert(id);
                albums.insert(album);
                out.changed.insert(album);
            }
        }
        for &(id, album) in gone {
            old(id, &mut folders)?;
            skip.insert(id);
            albums.insert(album);
            out.changed.insert(album);
            out.regrouped.insert(album);
        }
    }
    // Every other track of those folders, as stored.
    let mut members: Vec<group::Member> = fresh.iter().map(|f| member_of(&f.tags, &f.path)).collect();
    let mut stored: Vec<(i64, i64)> = Vec::new(); // (track id, album id) of members after the fresh ones
    {
        let mut st = tx.prepare_cached(
            "SELECT t.id, t.album_id, g.album_title, g.album_artist, g.compilation, t.disc_no, t.track_no, g.mb_album_id,
                    (SELECT x.name FROM track_artists x WHERE x.track_id = t.id AND x.featured = 0 ORDER BY x.position LIMIT 1)
             FROM track_tags g JOIN tracks t ON t.id = g.track_id WHERE g.group_folder = ?1",
        )?;
        let mut sorted: Vec<&String> = folders.iter().collect();
        sorted.sort();
        for folder in sorted {
            let rows = st.query_map([folder], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    group::Member {
                        folder: folder.clone(),
                        album: r.get(2)?,
                        album_artist: r.get(3)?,
                        compilation: r.get(4)?,
                        disc: r.get(5)?,
                        track: r.get(6)?,
                        mb_album: r.get(7)?,
                        main_artist: r.get(8)?,
                    },
                ))
            })?;
            for row in rows {
                let (id, album, m) = row?;
                if skip.contains(&id) {
                    continue;
                }
                albums.insert(album);
                stored.push((id, album));
                members.push(m);
            }
        }
    }
    let keys = group::keys(&members);

    // An album for every key: the one there is, or a new one.
    let mut album_of: HashMap<String, i64> = HashMap::new();
    let mut new_albums: HashMap<i64, Vec<i64>> = HashMap::new();
    {
        let mut find = tx.prepare_cached("SELECT id FROM albums WHERE key = ?1")?;
        let mut insert = tx.prepare_cached(
            "INSERT INTO albums (key, title, album_artist, folder, added_at, first_seen, added_source) VALUES (?1, '', '', ?2, ?3, ?3, ?4)",
        )?;
        let source = ctx.dated.then_some("files");
        for (i, key) in keys.iter().enumerate() {
            if album_of.contains_key(key) {
                continue;
            }
            let id = match find.query_row([key], |r| r.get::<_, i64>(0)).optional()? {
                // An album a server made (`remote`: one with the release id these files have)
                // that its first local files join: from now on a local album, dated as one new
                // to the library, so the library is the same whether the files or the server
                // came first.
                Some(id) if server_made(tx, id)? => {
                    tx.prepare_cached("UPDATE albums SET added_at = ?2, first_seen = ?2, added_source = ?3 WHERE id = ?1")?.execute(params![id, now_ms, source])?;
                    out.regrouped.insert(id);
                    id
                }
                Some(id) => id,
                None => {
                    let path = match i.checked_sub(fresh.len()) {
                        None => fresh[i].path.clone(),
                        Some(j) => PathBuf::from(tx.query_row("SELECT path FROM tracks WHERE id = ?1", [stored[j].0], |r| r.get::<_, String>(0))?),
                    };
                    insert.execute(params![key, album_folder(&path).to_string_lossy(), now_ms, source])?;
                    let id = tx.last_insert_rowid();
                    new_albums.insert(id, Vec::new());
                    out.regrouped.insert(id);
                    id
                }
            };
            album_of.insert(key.clone(), id);
            albums.insert(id);
        }
    }
    // Albums that took tracks from another album (merged, split, moved).
    let mut moved_from: HashMap<i64, Vec<i64>> = HashMap::new();
    let mut moved = |to: i64, from: i64, out: &mut Synced| {
        if to != from {
            moved_from.entry(to).or_default().push(from);
            out.regrouped.insert(to);
            out.regrouped.insert(from);
        }
    };

    // The files read.
    {
        let mut update = tx.prepare_cached(
            "UPDATE tracks SET album_id=?2, title=?3, artist=?4, disc_no=?5, track_no=?6, duration=?7, genre=?8,
             mtime=?9, size=?10, path=?11, codec=?12, sample_rate=?13, bit_depth=?14, bitrate=?15, channels=?16,
             tags_read=?17, from_name=?18 WHERE id=?1",
        )?;
        let mut insert = tx.prepare_cached(
            "INSERT INTO tracks (album_id, title, artist, disc_no, track_no, duration, genre, mtime, size, path,
             codec, sample_rate, bit_depth, bitrate, channels, tags_read, from_name, added_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
        )?;
        let mut set_tags = tx.prepare_cached(
            "INSERT OR REPLACE INTO track_tags (track_id, group_folder, album_title, album_artist, album_artist_mbids,
             album_artist_sort, artist_sort, date, original_date, release_date, label, release_type, mb_album_id, compilation, mb_track_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        )?;
        // In passes, the track rows first, then their tags, then their credits: rows of one
        // table written together sit together in the file, so a list read from a cold cache
        // (a long playlist, the Albums page) reads as few pages as before schema 8.
        let mut ids = Vec::with_capacity(fresh.len());
        for (i, f) in fresh.iter().enumerate() {
            let t = &f.tags;
            let album = album_of[&keys[i]];
            let (title, artist, _) = display_names(t, &f.path);
            let a = &t.audio;
            let path = f.path.to_string_lossy();
            let id = match f.row {
                Some((id, old)) => {
                    update.execute(params![
                        id, album, title, artist, t.disc_no, t.track_no, t.duration, t.genre, f.mtime, f.size, path,
                        a.codec.name(), a.sample_rate, a.bit_depth, a.bitrate, a.channels, TAGS_VERSION, t.from_name.bits()
                    ])?;
                    moved(album, old, &mut out);
                    id
                }
                None => {
                    insert.execute(params![
                        album, title, artist, t.disc_no, t.track_no, t.duration, t.genre, f.mtime, f.size, path,
                        a.codec.name(), a.sample_rate, a.bit_depth, a.bitrate, a.channels, TAGS_VERSION, t.from_name.bits(), now
                    ])?;
                    out.regrouped.insert(album);
                    tx.last_insert_rowid()
                }
            };
            out.changed.insert(album);
            ids.push(id);
        }
        for ((f, &id), m) in fresh.iter().zip(&ids).zip(&members) {
            let t = &f.tags;
            let mbids = (!t.album_artist_mbids.is_empty()).then(|| t.album_artist_mbids.join(";"));
            set_tags.execute(params![
                id, m.folder, t.album, t.album_artist, mbids, t.album_artist_sort, t.artist_sort, t.date, t.original_date,
                t.release_date, t.label, t.release_type, t.mb_album_id, t.compilation, t.mb_recording_id
            ])?;
        }
        for (f, &id) in fresh.iter().zip(&ids) {
            relations::set_track_artists(tx, id, &f.tags.artists, &mut touched)?;
        }
        for (f, &id) in fresh.iter().zip(&ids) {
            relations::set_track_genres(tx, id, &f.tags.genres, &mut touched)?;
        }
    }
    // The other tracks of those folders, where their album changed.
    {
        let mut set = tx.prepare_cached("UPDATE tracks SET album_id = ?2 WHERE id = ?1")?;
        for (j, &(id, old)) in stored.iter().enumerate() {
            let album = album_of[&keys[fresh.len() + j]];
            if album != old {
                set.execute(params![id, album])?;
                moved(album, old, &mut out);
            }
        }
    }
    // The tracks gone. One the server also has stays, as the server's (`remote::to_server_only`).
    {
        let mut delete = tx.prepare_cached("DELETE FROM tracks WHERE id = ?1")?;
        for &(id, _) in gone {
            if crate::remote::to_server_only(tx, id, &mut touched)? {
                continue;
            }
            relations::forget_track(tx, id, &mut touched)?;
            delete.execute([id])?;
        }
    }
    for (id, from) in &mut new_albums {
        if let Some(f) = moved_from.get(id) {
            from.extend(f);
        }
    }
    inherit(tx, &new_albums, &moved_from, ctx.earlier)?;
    for (id, from) in &new_albums {
        if from.iter().all(|f| new_albums.contains_key(f)) {
            out.created.insert(*id);
        }
    }
    if ctx.dated {
        // The earliest of its files, whichever batch each came in (`SyncCtx::dated`).
        let mut earliest: HashMap<i64, i64> = HashMap::new();
        for (i, f) in fresh.iter().enumerate() {
            if f.born > 0 {
                let at = earliest.entry(album_of[&keys[i]]).or_insert(i64::MAX);
                *at = (*at).min(f.born.min(now_ms));
            }
        }
        let mut set = tx.prepare_cached("UPDATE albums SET added_at = MIN(added_at, ?2) WHERE id = ?1 AND added_source = 'files'")?;
        for (album, at) in earliest {
            set.execute(params![album, at])?;
        }
    }
    albums.extend(out.regrouped.iter().copied());
    let mut sorted: Vec<i64> = albums.into_iter().collect();
    sorted.sort_unstable();
    let mut has_tracks = tx.prepare_cached("SELECT EXISTS(SELECT 1 FROM tracks WHERE album_id = ?1)")?;
    let mut delete_album = tx.prepare_cached("DELETE FROM albums WHERE id = ?1")?;
    // A server's catalog is matched again with what this wrote (`remote::reconcile`).
    crate::remote::mark_pending(tx, sorted.iter().copied())?;
    for id in sorted {
        if has_tracks.query_row([id], |r| r.get::<_, bool>(0))? {
            album_values(tx, id, &mut touched)?;
        } else if tx.query_row("SELECT EXISTS(SELECT 1 FROM albums WHERE id = ?1)", [id], |r| r.get::<_, bool>(0))? {
            relations::forget_album(tx, id, &mut touched)?;
            delete_album.execute([id])?;
        }
    }
    if ctx.defer_settle {
        relations::resolve_names(tx, &mut touched)?;
        out.unsettled = touched;
    } else {
        relations::resolve(tx, &mut touched)?;
    }
    out.changed.retain(|id| album_exists(tx, *id));
    out.regrouped.retain(|id| album_exists(tx, *id));
    out.created.retain(|id| album_exists(tx, *id));
    Ok(out)
}

/// An album a server made (`added_source` "server") that has no local track yet.
fn server_made(tx: &Connection, id: i64) -> rusqlite::Result<bool> {
    tx.prepare_cached(
        "SELECT added_source IS 'server' AND NOT EXISTS(SELECT 1 FROM tracks t WHERE t.album_id = a.id AND t.path NOT LIKE 'navidrome:%')
         FROM albums a WHERE a.id = ?1",
    )?
    .query_row([id], |r| r.get(0))
}

fn album_exists(tx: &Connection, id: i64) -> bool {
    tx.query_row("SELECT EXISTS(SELECT 1 FROM albums WHERE id = ?1)", [id], |r| r.get::<_, bool>(0)).unwrap_or(false)
}

/// One track of an album, for working out the album's values.
struct AlbumTrack {
    path: String,
    album: Option<String>,
    album_artist: Option<String>,
    album_artist_mbids: Option<String>,
    album_artist_sort: Option<String>,
    date: Option<String>,
    original_date: Option<String>,
    release_date: Option<String>,
    label: Option<String>,
    release_type: Option<String>,
    genre: Option<String>,
    member: group::Member,
    main_mbid: Option<String>,
}

/// An album's values from all its tracks, so they do not depend on which track a scan
/// reached last: for each, the most common value among the tracks that have one, ties
/// going to the album's first track (by disc, number and path; a value "2004" and one
/// "2004-03-15" are the same year, and the fullest date of the most common year wins). Its
/// album artist and whether it is a compilation by `group::decide_one`; its genres every
/// genre of its tracks; its folder its first track's.
///
/// An album with tracks from a server (`remote`) is worked out from its local tracks when it has
/// any (a file's tags win), else from the server's, whose folder is the server album's.
pub(crate) fn album_values(tx: &Connection, id: i64, touched: &mut Touched) -> rusqlite::Result<()> {
    let tracks: Vec<AlbumTrack> = {
        let mut st = tx.prepare_cached(
            "SELECT t.path, g.album_title, g.album_artist, g.album_artist_mbids, g.album_artist_sort, g.date,
                    g.original_date, g.release_date, g.label, g.release_type, t.genre, COALESCE(g.compilation, 0), t.disc_no,
                    t.track_no, g.mb_album_id, g.group_folder, x.name, x.mbid
             FROM tracks t LEFT JOIN track_tags g ON g.track_id = t.id LEFT JOIN track_artists x ON x.track_id = t.id AND x.position =
                  (SELECT MIN(y.position) FROM track_artists y WHERE y.track_id = t.id AND y.featured = 0)
             WHERE t.album_id = ?1 ORDER BY COALESCE(t.disc_no, 1), t.track_no, t.path",
        )?;
        st.query_map([id], |r| {
            Ok(AlbumTrack {
                path: r.get(0)?,
                album: r.get(1)?,
                album_artist: r.get(2)?,
                album_artist_mbids: r.get(3)?,
                album_artist_sort: r.get(4)?,
                date: r.get(5)?,
                original_date: r.get(6)?,
                release_date: r.get(7)?,
                label: r.get(8)?,
                release_type: r.get(9)?,
                genre: r.get(10)?,
                member: group::Member {
                    compilation: r.get(11)?,
                    disc: r.get(12)?,
                    track: r.get(13)?,
                    mb_album: r.get(14)?,
                    folder: r.get::<_, Option<String>>(15)?.unwrap_or_default(),
                    album: r.get(1)?,
                    album_artist: r.get(2)?,
                    main_artist: r.get(16)?,
                },
                main_mbid: r.get(17)?,
            })
        })?
        .collect::<rusqlite::Result<_>>()?
    };
    let local = tracks.iter().any(|t| !crate::remote::is_remote(&t.path));
    let tracks: Vec<AlbumTrack> = if local { tracks.into_iter().filter(|t| !crate::remote::is_remote(&t.path)).collect() } else { tracks };
    let Some(first) = tracks.first() else { return Ok(()) };
    let folder = if local { album_folder(Path::new(&first.path)).to_string_lossy().into_owned() } else { first.member.folder.clone() };
    let common = |f: fn(&AlbumTrack) -> &Option<String>| -> Option<String> {
        names::most_common(tracks.iter().filter_map(|t| f(t).as_ref()), |v| names::norm(v)).cloned()
    };
    let exact = |f: fn(&AlbumTrack) -> &Option<String>| -> Option<String> { names::most_common(tracks.iter().filter_map(|t| f(t).as_ref()), Clone::clone).cloned() };
    let title = names::most_common(tracks.iter().filter_map(|t| t.album.as_ref()), |v| names::norm(v))
        .map(|n| {
            // The most common spelling of that title.
            let norm = names::norm(n);
            names::most_common(tracks.iter().filter_map(|t| t.album.as_ref()).filter(|v| names::norm(v) == norm), Clone::clone).cloned().unwrap_or_else(|| n.clone())
        })
        .unwrap_or_else(|| if local { Path::new(&folder).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } else { String::new() });
    let members: Vec<&group::Member> = tracks.iter().map(|t| &t.member).collect();
    let by = group::decide_one(&members);
    let mut sort = None;
    let (artist, credits): (String, Vec<Credit>) = match &by {
        group::By::Explicit(norm) => {
            sort = exact(|t| &t.album_artist_sort);
            let pick = names::most_common(tracks.iter().filter(|t| t.album_artist.as_deref().map(names::norm).as_ref() == Some(norm)), |t| t.album_artist.clone())
                .or_else(|| tracks.iter().find(|t| t.album_artist.is_some()));
            match pick.and_then(|t| t.album_artist.clone().map(|a| (a, t.album_artist_mbids.clone()))) {
                Some((a, ids)) => {
                    let mut credits: Vec<Credit> = names::split_artists(&a).into_iter().map(|n| Credit::new(n, false)).collect();
                    let ids: Vec<&str> = ids.as_deref().map(|s| s.split(';').collect()).unwrap_or_default();
                    if ids.len() == credits.len() {
                        for (c, id) in credits.iter_mut().zip(ids) {
                            // A compilation retagged with a named album artist can still carry
                            // the shared id and sort name. Keep the other credits paired by position.
                            if id.eq_ignore_ascii_case(names::VARIOUS_ARTISTS_MBID) && !names::is_various(&c.name) {
                                sort = sort.filter(|s| !names::is_various(s));
                            } else {
                                c.mbid = Some(id.to_owned());
                            }
                        }
                    }
                    (a, credits)
                }
                None => (UNKNOWN_ARTIST.to_owned(), vec![Credit::new(UNKNOWN_ARTIST, false)]),
            }
        }
        group::By::Main(norm) if !norm.is_empty() => {
            let pick = names::most_common(tracks.iter().filter(|t| t.member.main_artist.as_deref().map(names::norm).as_ref() == Some(norm)), |t| t.member.main_artist.clone());
            match pick.and_then(|t| t.member.main_artist.clone().map(|a| (a, t.main_mbid.clone()))) {
                Some((a, mbid)) => (a.clone(), vec![Credit { name: a, mbid, featured: false }]),
                None => (UNKNOWN_ARTIST.to_owned(), vec![Credit::new(UNKNOWN_ARTIST, false)]),
            }
        }
        group::By::Main(_) => (UNKNOWN_ARTIST.to_owned(), vec![Credit::new(UNKNOWN_ARTIST, false)]),
        group::By::Various => {
            let tagged = names::most_common(tracks.iter().filter_map(|t| t.album_artist.as_ref()).filter(|a| names::is_various(a)), Clone::clone).cloned();
            let a = tagged.unwrap_or_else(|| names::VARIOUS_ARTISTS.to_owned());
            (a.clone(), vec![Credit::new(&a, false)])
        }
    };
    let date = album_date(tracks.iter().filter_map(|t| t.date.as_deref()));
    let original = album_date(tracks.iter().filter_map(|t| t.original_date.as_deref()));
    let release = album_date(tracks.iter().filter_map(|t| t.release_date.as_deref()));
    let label = common(|t| &t.label).map(|l| {
        let norm = names::norm(&l);
        names::most_common(tracks.iter().filter_map(|t| t.label.as_ref()).filter(|v| names::norm(v) == norm), Clone::clone).cloned().unwrap_or(l)
    });
    let genre = common(|t| &t.genre);
    let release_type = common(|t| &t.release_type);
    tx.prepare_cached(
        "UPDATE albums SET title=?2, album_artist=?3, album_artist_sort=?4, date=?5, original_date=?6, release_date=?7,
         genre=?8, label=?9, label_key=?10, release_type=?11, folder=?12, compilation=?13 WHERE id=?1",
    )?
    .execute(params![
        id,
        title,
        artist,
        sort,
        date,
        original,
        release,
        genre,
        label,
        label.as_deref().map(names::norm),
        release_type,
        folder,
        by == group::By::Various
    ])?;
    relations::set_album_artists(tx, id, &credits, touched)?;
    relations::set_album_genres(tx, id, touched)?;
    Ok(())
}

/// The album's date from its tracks': the most common year (ties: the first track's), and
/// of that year the fullest date given, the most common of those ("2004" on six tracks and
/// "2004-03-15" on four make "2004-03-15").
pub fn album_date<'a>(dates: impl Iterator<Item = &'a str> + Clone) -> Option<String> {
    let year = |d: &str| d.get(..4).filter(|y| y.bytes().all(|b| b.is_ascii_digit())).map(str::to_owned).unwrap_or_else(|| d.to_owned());
    let all: Vec<&str> = dates.collect();
    let y = names::most_common(all.iter(), |d| year(d))?;
    let y = year(y);
    let longest = all.iter().filter(|d| year(d) == y).map(|d| d.len()).max()?;
    names::most_common(all.iter().filter(|d| year(d) == y && d.len() == longest), |d| (*d).to_owned()).map(|d| (*d).to_owned())
}

/// What an album without any artist is shown as.
pub const UNKNOWN_ARTIST: &str = "Unknown Artist";

/// Pass the user's album data on when albums change identity: an album created by this
/// scan takes over the "added" date and the favourite of the albums its tracks came from
/// (`new_albums`: new album -> albums before), or else of an album left empty by this scan
/// with the same artist and title (its files came back under new paths but could not be
/// matched one by one); an album that existed and took in the tracks of an album this
/// scan emptied (a merge: a featured credit or a compilation now grouped as one) takes them
/// from that album. The oldest date wins; the favourite is kept if any was one, with its
/// earliest time. Run before the emptied albums are deleted.
fn inherit(tx: &Connection, new_albums: &HashMap<i64, Vec<i64>>, moved_from: &HashMap<i64, Vec<i64>>, earlier: Option<&HashSet<i64>>) -> rusqlite::Result<()> {
    let empty = |id: i64| -> rusqlite::Result<bool> { tx.query_row("SELECT NOT EXISTS(SELECT 1 FROM tracks WHERE album_id = ?1)", [id], |r| r.get(0)) };
    let mut plan: HashMap<i64, Vec<i64>> = HashMap::new();
    let new_ids: HashSet<i64> = new_albums.keys().copied().collect();
    let mut earlier: Vec<i64> = earlier.map(|e| e.iter().copied().filter(|id| !new_ids.contains(id)).collect()).unwrap_or_default();
    earlier.sort_unstable();
    if !new_albums.is_empty() || !earlier.is_empty() {
        // Albums this scan emptied (still in the table until the caller deletes them).
        let mut orphans: HashMap<(String, String), Vec<i64>> = HashMap::new();
        {
            let mut st = tx.prepare(
                "SELECT id, lower(album_artist), lower(title) FROM albums
                 WHERE id NOT IN (SELECT DISTINCT album_id FROM tracks)",
            )?;
            for row in st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))? {
                let (id, artist, title) = row?;
                if !new_ids.contains(&id) {
                    orphans.entry((artist, title)).or_default().push(id);
                }
            }
        }
        for (&id, from) in new_albums {
            let mut from: Vec<i64> = from.iter().copied().filter(|f| !new_ids.contains(f)).collect();
            if from.is_empty() {
                // Its values are not worked out yet: its tracks' album fields name it.
                let key: Option<(String, String)> = tx
                    .query_row(
                        "SELECT lower(COALESCE(g.album_artist, t.artist)), lower(COALESCE(g.album_title, '')) FROM tracks t
                         LEFT JOIN track_tags g ON g.track_id = t.id WHERE t.album_id = ?1
                         ORDER BY COALESCE(t.disc_no, 1), t.track_no, t.path LIMIT 1",
                        [id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                from = key.and_then(|k| orphans.get(&k).cloned()).unwrap_or_default();
            }
            plan.insert(id, from);
        }
        // Made of new files by an earlier batch of this scan (`SyncCtx::earlier`), as if it were
        // new here: it takes over from an album of its artist and title this scan emptied.
        if !orphans.is_empty() {
            let orphan_ids: HashSet<i64> = orphans.values().flatten().copied().collect();
            for id in earlier.into_iter().filter(|id| !orphan_ids.contains(id)) {
                let key: Option<(String, String)> = tx
                    .query_row(
                        "SELECT lower(COALESCE(g.album_artist, t.artist)), lower(COALESCE(g.album_title, '')) FROM tracks t
                         LEFT JOIN track_tags g ON g.track_id = t.id WHERE t.album_id = ?1
                         ORDER BY COALESCE(t.disc_no, 1), t.track_no, t.path LIMIT 1",
                        [id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                if let Some(from) = key.and_then(|k| orphans.get(&k).cloned()) {
                    plan.insert(id, from);
                }
            }
        }
    }
    for (&to, from) in moved_from {
        if new_ids.contains(&to) {
            continue;
        }
        let mut emptied = Vec::new();
        for &f in from {
            if !new_ids.contains(&f) && empty(f)? {
                emptied.push(f);
            }
        }
        if !emptied.is_empty() {
            emptied.push(to);
            plan.entry(to).or_default().extend(emptied);
        }
    }
    let mut dates = tx.prepare("SELECT added_at, first_seen, added_source FROM albums WHERE id = ?1")?;
    let mut set = tx.prepare("UPDATE albums SET added_at = ?2, first_seen = ?3, added_source = ?4 WHERE id = ?1")?;
    let mut fav = tx.prepare("SELECT added_at FROM favourite_albums WHERE album_id = ?1")?;
    let mut set_fav = tx.prepare(
        "INSERT INTO favourite_albums (album_id, added_at) VALUES (?1, ?2)
         ON CONFLICT(album_id) DO UPDATE SET added_at = MIN(added_at, excluded.added_at)",
    )?;
    let mut ids: Vec<&i64> = plan.keys().collect();
    ids.sort();
    for &id in ids {
        let mut from = plan[&id].clone();
        from.sort_unstable();
        from.dedup();
        let mut best: Option<(i64, i64, Option<String>)> = None;
        let mut favourite: Option<i64> = None;
        for f in from {
            let Some(d) = dates.query_row([f], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, Option<String>>(2)?))).optional()? else { continue };
            if best.as_ref().is_none_or(|b| d.0 < b.0) {
                best = Some(d);
            }
            if let Some(at) = fav.query_row([f], |r| r.get::<_, i64>(0)).optional()? {
                favourite = Some(favourite.map_or(at, |b: i64| b.min(at)));
            }
        }
        if let Some((added, first, source)) = best {
            set.execute(params![id, added, first, source])?;
        }
        if let Some(at) = favourite {
            set_fav.execute(params![id, at])?;
        }
    }
    Ok(())
}

/// What a stored path under `root` starts with: the root and a separator (either
/// kind, as the root may have been given with `/`).
fn root_prefixes(root: &Path) -> (String, String) {
    let r = root.to_string_lossy();
    if r.ends_with(['\\', '/']) {
        (r.clone().into_owned(), r.into_owned())
    } else {
        (format!("{r}\\"), format!("{r}/"))
    }
}

/// Drop everything under `root` from the library (the folder was removed from the
/// library, not from disk). Plays and favourites of those tracks go with them. One
/// delete in one transaction. A track a server also has stays, as the server's
/// (`remote::to_server_only`); a server's own tracks (no path under any folder) are never touched.
/// `keep`: the library folders that stay; what one of them holds too (one folder inside the
/// other, `outermost`) stays.
pub fn forget_root(conn: &mut Connection, root: &Path, keep: &[PathBuf]) -> rusqlite::Result<usize> {
    if root.as_os_str().is_empty() {
        return Ok(0);
    }
    let keep: Vec<&PathBuf> = keep.iter().filter(|k| within(k, root) || within(root, k)).collect();
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    #[cfg(windows)]
    let mut under: Vec<(i64, i64, String, bool)> = tx
        .prepare("SELECT id, album_id, path, remote_id IS NOT NULL FROM tracks WHERE path NOT LIKE 'navidrome:%'")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .filter(|(_, _, path, _)| within(Path::new(path), root))
        .collect();
    #[cfg(not(windows))]
    let mut under: Vec<(i64, i64, String, bool)> = {
        let (a, b) = root_prefixes(root);
        const UNDER: &str = "(substr(path, 1, length(?1)) = ?1 OR substr(path, 1, length(?2)) = ?2)";
        tx.prepare(&format!("SELECT id, album_id, path, remote_id IS NOT NULL FROM tracks WHERE {UNDER} AND path NOT LIKE 'navidrome:%'"))?
            .query_map(params![a, b], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?
    };
    under.retain(|(_, _, path, _)| !keep.iter().any(|k| within(Path::new(path), k)));
    let under: Vec<(i64, i64, bool)> = under.into_iter().map(|(id, album, _, shared)| (id, album, shared)).collect();
    let n = forget(&tx, &under)?;
    tx.commit()?;
    Ok(n)
}

/// Drop these tracks from the library, their files having been deleted on purpose (a download
/// removed), as `forget_root` does a folder's: one the server also has stays, as the server's.
/// Not left to a scan, whose missing-tracks guard could hold a large album back. Their songs
/// forget the files they were downloaded to (a file that only went missing is remembered: it may
/// come back, `remote::adopt`).
pub fn forget_tracks(conn: &mut Connection, ids: &[i64]) -> rusqlite::Result<usize> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut tracks = Vec::with_capacity(ids.len());
    {
        let mut st = tx.prepare("SELECT id, album_id, remote_id IS NOT NULL FROM tracks WHERE id = ?1 AND path NOT LIKE 'navidrome:%'")?;
        for id in ids {
            tracks.extend(st.query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional()?);
        }
        let mut undo = tx.prepare("UPDATE remote_songs SET data = json_remove(data, '$.downloaded') WHERE id = (SELECT remote_id FROM tracks WHERE id = ?1)")?;
        for (id, ..) in &tracks {
            undo.execute([id])?;
        }
    }
    let n = forget(&tx, &tracks)?;
    tx.commit()?;
    Ok(n)
}

/// Tracks with files (id, album, whether the server has it) leave the library, or become the
/// server's again; their albums, artists and genres are worked out again.
fn forget(tx: &Connection, under: &[(i64, i64, bool)]) -> rusqlite::Result<usize> {
    let mut touched = Touched::default();
    let mut albums: Vec<i64> = Vec::new();
    let mut n = 0;
    {
        let mut delete = tx.prepare("DELETE FROM tracks WHERE id = ?1 AND path NOT LIKE 'navidrome:%'")?;
        for (id, album, shared) in under {
            if *shared && crate::remote::to_server_only(tx, *id, &mut touched)? {
                albums.push(*album);
                n += 1;
            } else {
                relations::forget_track(tx, *id, &mut touched)?;
                n += delete.execute([id])?;
            }
        }
    }
    {
        let empty_albums: Vec<i64> = tx
            .prepare("SELECT id FROM albums WHERE id NOT IN (SELECT DISTINCT album_id FROM tracks)")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let mut delete_album = tx.prepare("DELETE FROM albums WHERE id = ?1")?;
        for id in empty_albums {
            relations::forget_album(tx, id, &mut touched)?;
            delete_album.execute([id])?;
        }
    }
    // An album with tracks elsewhere as well (in a folder inside or around this one, or in
    // another library folder altogether: one release id ties them): what is left of it
    // decides its values.
    let mut values: Vec<i64> = albums.iter().copied().chain(under.iter().map(|t| t.1)).collect();
    values.sort_unstable();
    values.dedup();
    for &album in &values {
        if album_exists(tx, album) {
            album_values(tx, album, &mut touched)?;
        }
    }
    albums.sort_unstable();
    albums.dedup();
    if !albums.is_empty() {
        crate::remote::mark_pending(tx, albums)?;
    }
    if !touched.is_empty() {
        relations::resolve(tx, &mut touched)?;
    }
    Ok(n)
}

/// What looking for an album's art came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Cover {
    /// Cached, by this stem.
    Cached(String),
    /// None there: no picture in the first track, no cover file.
    Missing,
    /// There, but caching it failed (it would not decode, or its files could not be
    /// written: on Windows a cached image open elsewhere cannot be replaced). Logged.
    Failed,
}

/// Embedded picture of the album's first track, else a cover file in the folder
/// (the disc subfolder first, then the album folder).
fn album_art_on(cache: &ArtCache, folder: &Path, first_track: &Path, disk: &walk::Disk) -> Cover {
    disk.wait();
    let mut failed = false;
    if let Ok((_, Some(bytes))) = tags::read(first_track, true) {
        match cache.store(&bytes) {
            Ok(stem) => return Cover::Cached(stem),
            Err(e) => {
                log::warn!("embedded art in {}: {e}", first_track.display());
                failed = true;
            }
        }
    }
    let track_dir = first_track.parent().unwrap_or(folder);
    disk.wait();
    let cover = art::find_folder_cover(track_dir).or_else(|| {
        disk.wait();
        art::find_folder_cover(folder)
    });
    let Some(cover) = cover else { return if failed { Cover::Failed } else { Cover::Missing } };
    disk.wait();
    match cache.store_file(&cover) {
        Ok(stem) => Cover::Cached(stem),
        Err(e) => {
            log::warn!("cover {}: {e}", cover.display());
            Cover::Failed
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_compared_as_the_file_system_does() {
        let p = Path::new;
        assert!(within(p("/m/Ann/1.flac"), p("/m/Ann")) && within(p("/m"), p("/m")));
        assert!(!within(p("/m/Anna"), p("/m/Ann")) && !within(p("/m"), p("/m/Ann")));
        assert_eq!(within(p("/M/ann/1.flac"), p("/m/Ann")), FOLDS_CASE);
        assert_eq!(path_key(p("/m/E\u{301}")) == path_key(p("/m/\u{e9}")), FOLDS_CASE);
        // A changed file's folder, the ones inside another left out; the library folder itself is
        // all of it.
        let roots = [PathBuf::from("/m")];
        let got = scopes(&["/m/b/1.flac".into(), "/m/b/c/2.flac".into(), "/m/B/3.flac".into(), "/x/4.flac".into()], &roots).unwrap();
        assert_eq!(got.len(), if FOLDS_CASE { 1 } else { 2 }, "{got:?}");
        assert_eq!(scopes(&["/m/1.flac".into()], &roots), None);
    }

    #[test]
    fn a_path_is_spelled_as_the_disk_has_it() {
        let dir = crate::testdir::TestDir::new("spelled");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Ann/Night")).unwrap();
        let file = dir.join("Ann/Night/1.flac");
        std::fs::write(&file, "x").unwrap();
        assert_eq!(as_on_disk(&file, &dir), file);
        let other = dir.join("ann/NIGHT/1.flac");
        // Where the disk ignores case, one file; elsewhere nothing is there, and nothing changes.
        assert_eq!(as_on_disk(&other, &dir), if other.exists() { file } else { other });
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("Ann"), dir.join("Link")).unwrap();
            let linked = dir.join("Link/Night/1.flac");
            assert_eq!(as_on_disk(&linked, &dir), linked);
        }
    }

    /// Files named `panics-here*` make the tag reader panic, as a malformed file might
    /// inside lofty.
    pub(super) fn maybe_panic(path: &Path) {
        if path.file_name().is_some_and(|n| n.to_string_lossy().starts_with("panics-here")) {
            panic!("simulated reader panic");
        }
    }

    /// Every file the scan's readers open, counted (tests run side by side: by full path).
    static READS: Mutex<Option<HashMap<PathBuf, usize>>> = Mutex::new(None);

    /// The scan's readers are about to read `path`.
    pub(super) fn reading(path: &Path) {
        *READS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).entry(path.to_path_buf()).or_default() += 1;
        maybe_panic(path);
    }

    /// Where a test makes the disk fail: listing a folder (the walk), looking at an entry of
    /// one (the walk), looking at a path once more before its track is removed (the prune).
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) enum Fault {
        List,
        Look,
        Exists,
    }

    /// The faults set, by full path (tests run side by side).
    static FAULTS: Mutex<Vec<(Fault, PathBuf, std::io::ErrorKind)>> = Mutex::new(Vec::new());

    /// From now on, `at` on `path` fails with `kind`.
    pub(super) fn set_fault(at: Fault, path: &Path, kind: std::io::ErrorKind) {
        FAULTS.lock().unwrap_or_else(|e| e.into_inner()).push((at, path.to_path_buf(), kind));
    }

    /// Every fault under `dir` cleared.
    pub(super) fn clear_faults(dir: &Path) {
        FAULTS.lock().unwrap_or_else(|e| e.into_inner()).retain(|(_, p, _)| !p.starts_with(dir));
        UNPLUGS.lock().unwrap_or_else(|e| e.into_inner()).retain(|(p, _, _, _)| !p.starts_with(dir));
    }

    /// Drives unplugged mid-walk: (folder whose listing unplugs it, root, where the root goes,
    /// whether an empty folder is left at the root's place, as a mount point on Linux).
    static UNPLUGS: Mutex<Vec<(PathBuf, PathBuf, PathBuf, bool)>> = Mutex::new(Vec::new());

    /// When the walk is about to list `at`, `root` goes (moved to `aside`), as a drive unplugged.
    pub(super) fn set_unplug(at: &Path, root: &Path, aside: &Path, leave_empty: bool) {
        UNPLUGS.lock().unwrap_or_else(|e| e.into_inner()).push((at.to_path_buf(), root.to_path_buf(), aside.to_path_buf(), leave_empty));
    }

    /// The walk is about to list `dir`.
    pub(super) fn listing(dir: &Path) {
        let mut unplugs = UNPLUGS.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = unplugs.iter().position(|(at, _, _, _)| at == dir) {
            let (_, root, aside, leave_empty) = unplugs.remove(i);
            std::fs::rename(&root, aside).unwrap();
            if leave_empty {
                std::fs::create_dir(&root).unwrap();
            }
        }
    }

    /// The error a test set for `at` on `path`, if any.
    pub(super) fn fault(at: Fault, path: &Path) -> Option<std::io::Error> {
        let faults = FAULTS.lock().unwrap_or_else(|e| e.into_inner());
        faults.iter().find(|(a, p, _)| *a == at && p == path).map(|(_, _, kind)| std::io::Error::new(*kind, format!("simulated {at:?} failure")))
    }

    /// How many times each file under `dir` was read, and forget them.
    pub(super) fn reads_under(dir: &Path) -> HashMap<PathBuf, usize> {
        let mut all = READS.lock().unwrap_or_else(|e| e.into_inner());
        let map = all.get_or_insert_with(HashMap::new);
        let mine: Vec<PathBuf> = map.keys().filter(|p| p.starts_with(dir)).cloned().collect();
        mine.into_iter().filter_map(|p| map.remove_entry(&p)).collect()
    }

    #[test]
    fn guarded_turns_a_panic_into_an_error() {
        assert_eq!(guarded(|| Ok::<_, String>(3)), Ok(3));
        assert_eq!(guarded(|| Err::<i32, _>("no".to_owned())), Err("no".to_owned()));
        assert_eq!(guarded::<i32>(|| panic!("boom")), Err("panicked: boom".to_owned()));
        let n = 7;
        assert_eq!(guarded::<i32>(|| panic!("boom {n}")), Err("panicked: boom 7".to_owned()));
    }

    #[test]
    fn disc_subfolders_belong_to_the_album() {
        assert_eq!(album_folder(Path::new("M:/A/Album/CD2/01.flac")), PathBuf::from("M:/A/Album"));
        assert_eq!(album_folder(Path::new("M:/A/Album/Disc 1/01.flac")), PathBuf::from("M:/A/Album"));
        assert_eq!(album_folder(Path::new("M:/A/Discovery/01.flac")), PathBuf::from("M:/A/Discovery"));
        assert_eq!(album_folder(Path::new("M:/A/CDs/01.flac")), PathBuf::from("M:/A/CDs"));
    }

    /// End to end: real (tiny, silent) WAV files with ID3 tags, scanned into a fresh
    /// database, to pin down when "recently added" is stamped and when it is kept.
    mod added_dates {
        use super::super::*;
        use lofty::config::WriteOptions;
        use lofty::prelude::*;
        use lofty::tag::{ItemKey, Tag, TagType};

        struct Lib {
            dir: PathBuf,
            conn: Connection,
            art: ArtCache,
        }

        impl Lib {
            fn new(name: &str) -> Self {
                let dir = std::env::temp_dir().join(format!("mp-scan-test-{name}-{}", std::process::id()));
                let _ = std::fs::remove_dir_all(&dir);
                std::fs::create_dir_all(dir.join("music")).unwrap();
                let conn = crate::db::open_in_memory().unwrap();
                let art = ArtCache::new(dir.join("art"));
                Self { dir, conn, art }
            }
            fn music(&self) -> PathBuf {
                self.dir.join("music")
            }
            /// Write `rel` as a short silent WAV tagged with album artist, album, title
            /// and optionally a MusicBrainz release id. Bumps the mtime so a rescan
            /// re-reads it.
            fn file(&self, rel: &str, artist: &str, album: &str, title: &str, mbid: Option<&str>) {
                let path = self.music().join(rel);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                let rate = 8000u32;
                let data = vec![0u8; 800];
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
                tag.insert_text(ItemKey::AlbumArtist, artist.into());
                tag.insert_text(ItemKey::TrackArtist, artist.into());
                tag.insert_text(ItemKey::AlbumTitle, album.into());
                tag.insert_text(ItemKey::TrackTitle, title.into());
                if let Some(mb) = mbid {
                    tag.insert_text(ItemKey::MusicBrainzReleaseId, mb.into());
                }
                tag.save_to_path(&path, WriteOptions::default()).unwrap();
                // Different size or mtime than before, so the scanner re-reads it.
                let f = std::fs::File::options().write(true).open(&path).unwrap();
                let later = std::time::SystemTime::now() + std::time::Duration::from_secs(self.bump());
                f.set_modified(later).unwrap();
            }
            fn bump(&self) -> u64 {
                let n: i64 = self.conn.query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0)).unwrap();
                10 + n as u64 * 3 + std::time::SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64 % 7
            }
            fn scan(&mut self) {
                let roots = vec![self.music()];
                scan(&mut self.conn, &self.art, &roots, &|_| {}).unwrap();
            }
            /// Pretend every album so far was first seen long ago.
            fn age_all(&self) {
                self.conn.execute("UPDATE albums SET added_at = 1000, first_seen = 1000", []).unwrap();
            }
            fn added(&self, title: &str) -> i64 {
                self.conn.query_row("SELECT added_at FROM albums WHERE title = ?1", [title], |r| r.get(0)).unwrap()
            }
            fn albums(&self) -> i64 {
                self.conn.query_row("SELECT COUNT(*) FROM albums", [], |r| r.get(0)).unwrap()
            }
        }

        impl Drop for Lib {
            fn drop(&mut self) {
                super::clear_faults(&self.dir);
                // A test may have opened a database file in the folder (`old_state`): closed
                // first, or Windows will not remove it.
                if let Ok(c) = Connection::open_in_memory() {
                    drop(std::mem::replace(&mut self.conn, c));
                }
                let _ = std::fs::remove_dir_all(&self.dir);
            }
        }

        #[test]
        fn a_panic_in_one_file_is_that_files_error() {
            let mut lib = Lib::new("panic");
            lib.file("A/Album/01.wav", "A", "Album", "one", None);
            lib.file("A/Album/panics-here.wav", "A", "Album", "two", None);
            lib.file("A/Album/03.wav", "A", "Album", "three", None);
            let roots = vec![lib.music()];
            let r = scan(&mut lib.conn, &lib.art, &roots, &|_| {}).expect("the scan completes");
            assert_eq!(r.errors.len(), 1, "{:?}", r.errors);
            assert!(r.errors[0].0.ends_with("panics-here.wav"));
            assert!(r.errors[0].1.contains("panicked"), "{}", r.errors[0].1);
            let n: i64 = lib.conn.query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0)).unwrap();
            assert_eq!(n, 2, "the other files are indexed");
        }

        #[test]
        fn new_albums_are_stamped_and_kept() {
            let mut lib = Lib::new("stamp");
            lib.file("A/Old/01.wav", "A", "Old", "one", None);
            lib.scan();
            lib.age_all();
            lib.scan();
            assert_eq!(lib.added("Old"), 1000, "an unchanged rescan keeps the date");
            lib.file("B/New/01.wav", "B", "New", "one", None);
            lib.scan();
            assert_eq!(lib.added("Old"), 1000);
            assert!(lib.added("New") > 1_700_000_000_000, "a new album is stamped now, in milliseconds");
        }

        impl Lib {
            /// The path as the scanner stores it (walkdir joins with `\` on Windows).
            fn p(&self, rel: &str) -> String {
                rel.split('/').fold(self.music(), |p, c| p.join(c)).to_string_lossy().into_owned()
            }
            fn id(&self, rel: &str) -> Option<i64> {
                self.conn.query_row("SELECT id FROM tracks WHERE path = ?1", [self.p(rel)], |r| r.get(0)).optional().unwrap()
            }
            fn tracks(&self) -> i64 {
                self.conn.query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0)).unwrap()
            }
            fn mv(&self, from: &str, to: &str) {
                let to = PathBuf::from(self.p(to));
                std::fs::create_dir_all(to.parent().unwrap()).unwrap();
                std::fs::rename(self.p(from), to).unwrap();
            }
            /// Play, favourite and add to a playlist, as a user would.
            fn history(&self, id: i64) -> i64 {
                crate::query::record_play(&self.conn, id).unwrap();
                crate::query::record_play(&self.conn, id).unwrap();
                crate::query::toggle_favourite_track(&self.conn, id).unwrap();
                let pl = crate::query::create_playlist(&self.conn, "mix").unwrap();
                crate::query::add_to_playlist(&self.conn, pl, &[id]).unwrap();
                pl
            }
            fn has_history(&self, id: i64, playlist: i64) -> bool {
                let plays = crate::query::play_count(&self.conn, id).unwrap();
                let fav = crate::query::is_favourite_track(&self.conn, id).unwrap();
                let listed = crate::query::playlist_tracks(&self.conn, playlist).unwrap().iter().any(|t| t.id == id);
                plays == 2 && fav && listed
            }
            fn plays_total(&self) -> i64 {
                self.conn.query_row("SELECT COUNT(*) FROM plays", [], |r| r.get(0)).unwrap()
            }
            fn scan_report(&mut self, opts: Options) -> Report {
                let roots = vec![self.music()];
                scan_with(&mut self.conn, &self.art, &roots, opts, &|_| {}).unwrap()
            }
        }

        #[test]
        fn a_moved_folder_keeps_track_history_and_the_album_favourite() {
            let mut lib = Lib::new("move-history");
            lib.file("A/Old/01.wav", "A", "Old", "one", None);
            lib.file("A/Old/02.wav", "A", "Old", "two", None);
            lib.scan();
            let id = lib.id("A/Old/01.wav").unwrap();
            let pl = lib.history(id);
            let album: i64 = lib.conn.query_row("SELECT album_id FROM tracks WHERE id = ?1", [id], |r| r.get(0)).unwrap();
            crate::query::toggle_favourite_album(&lib.conn, album).unwrap();
            // Untagged album (no MusicBrainz id): the album key has the folder in it.
            lib.mv("A/Old", "B/Elsewhere/Old (2020)");
            let r = lib.scan_report(Options::default());
            assert_eq!((r.moved, r.removed), (2, 0), "{r:?}");
            assert_eq!(lib.id("B/Elsewhere/Old (2020)/01.wav"), Some(id), "same row, new path");
            assert!(lib.has_history(id, pl));
            assert_eq!(lib.tracks(), 2);
            assert_eq!(lib.albums(), 1);
            let new_album: i64 = lib.conn.query_row("SELECT album_id FROM tracks WHERE id = ?1", [id], |r| r.get(0)).unwrap();
            assert_ne!(new_album, album, "a new album row (its key changed)");
            assert!(crate::query::is_favourite_album(&lib.conn, new_album).unwrap(), "that kept the favourite");
        }

        #[test]
        fn a_renamed_file_keeps_its_history() {
            let mut lib = Lib::new("rename");
            lib.file("A/Old/01.wav", "A", "Old", "one", None);
            lib.file("A/Old/02.wav", "A", "Old", "two", None);
            lib.scan();
            let id = lib.id("A/Old/01.wav").unwrap();
            let pl = lib.history(id);
            lib.mv("A/Old/01.wav", "A/Old/01 - One.wav");
            let r = lib.scan_report(Options::default());
            assert_eq!(r.moved, 1);
            assert_eq!(lib.id("A/Old/01 - One.wav"), Some(id));
            assert!(lib.has_history(id, pl));
        }

        fn many(lib: &Lib, n: usize) {
            for i in 0..n {
                lib.file(&format!("Art {}/Album {}/{i:02}.wav", i % 3, i / 4), "A", &format!("Album {}", i / 4), &format!("t{i}"), None);
            }
        }

        #[test]
        fn a_root_found_empty_is_held_until_confirmed() {
            let mut lib = Lib::new("guard");
            many(&lib, 30);
            lib.scan();
            let id = lib.id("Art 0/Album 0/00.wav").unwrap();
            let pl = lib.history(id);
            // The folder is still there but everything in it is gone (an empty mount).
            let aside = lib.dir.join("aside");
            std::fs::rename(lib.music(), &aside).unwrap();
            std::fs::create_dir_all(lib.music()).unwrap();
            let r = lib.scan_report(Options::default());
            assert_eq!(r.removed, 0);
            assert_eq!(r.held, vec![Held { root: lib.music(), missing: 30, known: 30, unreadable: None }]);
            assert_eq!(lib.tracks(), 30, "kept");
            // It comes back: everything as it was, nothing held.
            std::fs::remove_dir_all(lib.music()).unwrap();
            std::fs::rename(&aside, lib.music()).unwrap();
            let r = lib.scan_report(Options::default());
            assert!(r.held.is_empty() && r.removed == 0, "{r:?}");
            assert!(lib.has_history(id, pl));
            // Gone again, and this time the user confirms: removed.
            std::fs::remove_dir_all(lib.music()).unwrap();
            std::fs::create_dir_all(lib.music()).unwrap();
            assert_eq!(lib.scan_report(Options::default()).held.len(), 1);
            let r = lib.scan_report(Options { confirm_removal: true, ..Default::default() });
            assert_eq!((r.removed, r.held.len()), (30, 0));
            assert_eq!((lib.tracks(), lib.albums()), (0, 0));
        }

        /// The drive goes part way through the walk (a third of the library walked: enough for the
        /// guard to let a removal through): what was not reached is held, not removed. Gone at
        /// once (a drive letter) or leaving an empty folder behind (a mount point on Linux).
        #[test]
        fn a_drive_unplugged_mid_walk_keeps_what_was_not_walked() {
            for leave_empty in [false, true] {
                let mut lib = Lib::new(&format!("unplug-{leave_empty}"));
                many(&lib, 60);
                lib.scan();
                let id = lib.id("Art 2/Album 0/02.wav").unwrap();
                let pl = lib.history(id);
                let aside = lib.dir.join("aside");
                super::set_unplug(&lib.music().join("Art 1"), &lib.music(), &aside, leave_empty);
                let r = lib.scan_report(Options::default());
                assert_eq!(r.removed, 0, "{r:?}");
                assert_eq!(held_unread(&r), vec![(lib.music(), 40, 60)], "{r:?}");
                assert_eq!(lib.tracks(), 60);
                // Plugged back in: all there, history and all.
                if leave_empty {
                    std::fs::remove_dir(lib.music()).unwrap();
                }
                std::fs::rename(&aside, lib.music()).unwrap();
                let r = lib.scan_report(Options::default());
                assert!(r.held.is_empty() && r.removed == 0, "{r:?}");
                assert!(lib.has_history(id, pl));
            }
        }

        #[test]
        fn forgetting_a_root_removes_only_what_is_under_it() {
            let mut lib = Lib::new("forget");
            lib.file("A/X/01.wav", "A", "X", "one", None);
            lib.file("AB/Y/01.wav", "A", "Y", "two", None);
            lib.scan();
            let id = lib.id("A/X/01.wav").unwrap();
            lib.history(id);
            let root = PathBuf::from(lib.p("A"));
            let n = forget_root(&mut lib.conn, &root, &[]).unwrap();
            assert_eq!(n, 1);
            assert_eq!(lib.id("A/X/01.wav"), None);
            assert!(lib.id("AB/Y/01.wav").is_some(), "a sibling sharing the name's start stays");
            assert_eq!((lib.albums(), lib.plays_total()), (1, 0));
        }

        impl Lib {
            /// A partial scan of what the watcher would report for these paths.
            fn scan_changed(&mut self, changed: &[&str]) -> Report {
                let roots = vec![self.music()];
                let paths: Vec<PathBuf> = changed.iter().map(|c| PathBuf::from(self.p(c))).collect();
                let only = scopes(&paths, &roots);
                assert!(only.is_some(), "{changed:?} needs a full scan");
                scan_with(&mut self.conn, &self.art, &roots, Options { only, ..Default::default() }, &|_| {}).unwrap()
            }
        }

        #[test]
        fn a_partial_scan_reads_only_its_folders_and_adds_what_is_new() {
            let mut lib = Lib::new("partial-add");
            lib.file("A/One/01.wav", "A", "One", "one", None);
            lib.file("B/Two/01.wav", "B", "Two", "two", None);
            lib.scan();
            lib.file("A/One/02.wav", "A", "One", "one b", None);
            // Changed too, but not reported: a partial scan of A/One does not look.
            lib.file("B/Two/01.wav", "B", "Two", "two retitled", None);
            let r = lib.scan_changed(&["A/One/02.wav"]);
            assert!(r.partial && r.read == 1 && r.files == 2, "{r:?}");
            assert_eq!(lib.tracks(), 3);
            let title: String = lib.conn.query_row("SELECT title FROM tracks WHERE path = ?1", [lib.p("B/Two/01.wav")], |r| r.get(0)).unwrap();
            assert_eq!(title, "two");
        }

        /// What a scan held because it could not read it: (path, missing, known).
        fn held_unread(r: &Report) -> Vec<(PathBuf, usize, usize)> {
            r.held.iter().filter(|h| h.unreadable.is_some()).map(|h| (h.root.clone(), h.missing, h.known)).collect()
        }

        #[test]
        fn a_folder_that_cannot_be_listed_keeps_its_tracks() {
            use super::{Fault, set_fault};
            let mut lib = Lib::new("unlistable");
            lib.file("A/One/01.wav", "A", "One", "one", None);
            lib.file("A/One/02.wav", "A", "One", "two", None);
            lib.file("B/Two/01.wav", "B", "Two", "x", None);
            lib.scan();
            let id = lib.id("A/One/01.wav").unwrap();
            let pl = lib.history(id);
            // A share's error on one folder mid-walk; meanwhile a file elsewhere really goes.
            let one = PathBuf::from(lib.p("A/One"));
            set_fault(Fault::List, &one, std::io::ErrorKind::PermissionDenied);
            std::fs::remove_file(lib.p("B/Two/01.wav")).unwrap();
            let r = lib.scan_report(Options::default());
            assert_eq!(r.removed, 1, "what is really gone goes: {r:?}");
            assert_eq!(held_unread(&r), vec![(one.clone(), 2, 2)]);
            assert!(r.errors.iter().any(|(p, _)| *p == one), "and the folder is in the unreadable list: {r:?}");
            assert_eq!(lib.tracks(), 2);
            assert!(lib.has_history(id, pl));
            // Confirming the guard's removal does not remove what was not seen.
            let r = lib.scan_report(Options { confirm_removal: true, ..Default::default() });
            assert_eq!((r.removed, lib.tracks(), held_unread(&r).len()), (0, 2, 1));
            // It reads again: nothing held, nothing lost.
            super::clear_faults(&lib.dir);
            let r = lib.scan_report(Options::default());
            assert!(r.held.is_empty() && r.removed == 0 && r.errors.is_empty(), "{r:?}");
            assert!(lib.has_history(id, pl));
            // Really gone: removed.
            std::fs::remove_dir_all(&one).unwrap();
            let r = lib.scan_report(Options::default());
            assert_eq!((r.removed, lib.tracks()), (2, 0));
        }

        // ---- schema 8: several artists, grouping by all of a folder's tracks ----------------

        impl Lib {
            /// Write `rel` as a short silent WAV with these ID3v2.4 items (a key given twice
            /// is a multi-valued item, NUL-separated). Bumps the mtime.
            fn tagged(&self, rel: &str, items: &[(ItemKey, &str)]) {
                let path = self.music().join(rel);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                // Even: a RIFF chunk of odd length needs a pad byte the tag writer will not add.
                let data = vec![0u8; 800 + 2 * rel.len()];
                let mut w = Vec::new();
                w.extend_from_slice(b"RIFF");
                w.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
                w.extend_from_slice(b"WAVEfmt ");
                w.extend_from_slice(&16u32.to_le_bytes());
                w.extend_from_slice(&1u16.to_le_bytes());
                w.extend_from_slice(&1u16.to_le_bytes());
                w.extend_from_slice(&8000u32.to_le_bytes());
                w.extend_from_slice(&8000u32.to_le_bytes());
                w.extend_from_slice(&1u16.to_le_bytes());
                w.extend_from_slice(&8u16.to_le_bytes());
                w.extend_from_slice(b"data");
                w.extend_from_slice(&(data.len() as u32).to_le_bytes());
                w.extend_from_slice(&data);
                std::fs::write(&path, w).unwrap();
                if !items.is_empty() {
                    let mut tag = Tag::new(TagType::Id3v2);
                    for (k, v) in items {
                        tag.push(lofty::tag::TagItem::new(*k, lofty::tag::ItemValue::Text((*v).to_owned())));
                    }
                    tag.save_to_path(&path, WriteOptions::default()).unwrap();
                }
                let f = std::fs::File::options().write(true).open(&path).unwrap();
                let later = std::time::SystemTime::now() + std::time::Duration::from_secs(self.bump());
                f.set_modified(later).unwrap();
            }
            /// (title, album artist, compilation) of the album a track is in.
            fn album_of(&self, rel: &str) -> (String, String, bool) {
                self.conn
                    .query_row(
                        "SELECT a.title, a.album_artist, a.compilation FROM tracks t JOIN albums a ON a.id = t.album_id WHERE t.path = ?1",
                        [self.p(rel)],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .unwrap()
            }
            fn album_id(&self, rel: &str) -> i64 {
                self.conn.query_row("SELECT album_id FROM tracks WHERE path = ?1", [self.p(rel)], |r| r.get(0)).unwrap()
            }
            fn artist_page(&self, name: &str) -> (Vec<String>, Vec<String>) {
                let a = crate::query::find_artist(&self.conn, name).unwrap().unwrap_or_else(|| panic!("no artist {name}"));
                let (own, appears) = crate::query::artist_albums(&self.conn, a.id).unwrap();
                (own.into_iter().map(|a| a.title).collect(), appears.into_iter().map(|a| a.title).collect())
            }
            /// Albums without tracks, artists and genres nothing credits: none, ever.
            fn assert_no_orphans(&self) {
                let n = |sql: &str| -> i64 { self.conn.query_row(sql, [], |r| r.get(0)).unwrap() };
                assert_eq!(n("SELECT COUNT(*) FROM albums WHERE id NOT IN (SELECT album_id FROM tracks)"), 0, "empty albums");
                assert_eq!(
                    n("SELECT COUNT(*) FROM artists WHERE id NOT IN (SELECT artist_id FROM track_artists UNION SELECT artist_id FROM album_artists)"),
                    0,
                    "artists nothing credits"
                );
                assert_eq!(n("SELECT COUNT(*) FROM genres WHERE id NOT IN (SELECT genre_id FROM track_genres UNION SELECT genre_id FROM album_genres)"), 0);
                assert_eq!(n("SELECT COUNT(*) FROM favourite_albums WHERE album_id NOT IN (SELECT id FROM albums)"), 0);
            }
        }

        use ItemKey as K;

        #[test]
        fn various_artists_id_does_not_override_named_album_artists() {
            let mut lib = Lib::new("various-id");
            let va = "89ad4ac3-39f7-470e-963a-56509c546377";
            for (title, artist, id, sort) in [
                ("First", "Glass Owls", "owls", ""),
                ("Second", "Glass Owls", "", ""),
                ("Third", "Glass Owls", va, "Various Artists"),
                ("Fourth", "The Foxes", va, "Foxes, The"),
                ("Mix", "VA", va, ""),
            ] {
                let mut tags = vec![(K::AlbumTitle, title), (K::AlbumArtist, artist), (K::TrackArtist, "Guest")];
                if !id.is_empty() {
                    tags.push((K::MusicBrainzReleaseArtistId, id));
                }
                if !sort.is_empty() {
                    tags.push((K::AlbumArtistSortOrder, sort));
                }
                lib.tagged(&format!("{title}/1.wav"), &tags);
            }
            lib.scan();
            assert_eq!(lib.artist_page("mb:owls").0, ["First", "Second", "Third"]);
            assert_eq!(lib.artist_page("The Foxes").0, ["Fourth"]);
            assert_eq!(lib.album_of("Mix/1.wav"), ("Mix".into(), "VA".into(), true));
            let sort = |title: &str| -> Option<String> {
                lib.conn.query_row("SELECT sort_artist FROM albums WHERE title = ?1", [title], |r| r.get(0)).unwrap()
            };
            assert_eq!(sort("Third"), None);
            assert_eq!(sort("Fourth").as_deref(), Some("Foxes, The"));

            // A second real id still makes unidentified credits ambiguous.
            lib.tagged("Other/1.wav", &[(K::AlbumTitle, "Other"), (K::AlbumArtist, "Glass Owls"), (K::MusicBrainzReleaseArtistId, "other")]);
            lib.scan();
            assert_eq!(lib.artist_page("mb:owls").0, ["First"]);
            assert_eq!(lib.artist_page("mb:other").0, ["Other"]);
            assert_eq!(lib.artist_page("n:glass owls").0, ["Second", "Third"]);
            lib.assert_no_orphans();
        }

        #[test]
        fn a_compilation_without_an_album_artist_is_one_album() {
            let mut lib = Lib::new("comp");
            for (t, a) in ["Mara Lind", "Theo Vance", "Ines Okafor"].iter().enumerate() {
                let n = (t + 1).to_string();
                lib.tagged(&format!("Comp/Summer/{n}.wav"), &[(K::TrackArtist, a), (K::AlbumTitle, "Summer Hits"), (K::TrackTitle, a), (K::TrackNumber, &n)]);
            }
            // Two albums of one title in one folder, no album artist: the folder decides, one
            // compilation, whatever the numbers say.
            for a in ["Copper Monks", "Lunar Sparrows"] {
                for t in 1..=2 {
                    let n = t.to_string();
                    lib.tagged(&format!("Mixed/Hits/{a} {n}.wav"), &[(K::TrackArtist, a), (K::AlbumTitle, "Greatest Hits"), (K::TrackTitle, a), (K::TrackNumber, &n)]);
                }
            }
            // With album artist tags, two albums.
            for a in ["Copper Monks", "Lunar Sparrows"] {
                for t in 1..=2 {
                    let n = t.to_string();
                    lib.tagged(&format!("Tagged/Hits/{a} {n}.wav"), &[(K::TrackArtist, a), (K::AlbumArtist, a), (K::AlbumTitle, "Greatest Hits"), (K::TrackTitle, a), (K::TrackNumber, &n)]);
                }
            }
            lib.scan();
            assert_eq!(lib.album_of("Comp/Summer/1.wav"), ("Summer Hits".into(), "Various Artists".into(), true));
            assert_eq!(lib.album_id("Comp/Summer/1.wav"), lib.album_id("Comp/Summer/3.wav"));
            assert_eq!(lib.artist_page("Various Artists"), (vec!["Greatest Hits".to_owned(), "Summer Hits".to_owned()], vec![]));
            assert_eq!(lib.artist_page("Theo Vance"), (vec![], vec!["Summer Hits".to_owned()]), "appears on the compilation");
            assert_eq!(lib.album_id("Mixed/Hits/Copper Monks 1.wav"), lib.album_id("Mixed/Hits/Lunar Sparrows 2.wav"));
            assert_eq!(lib.album_of("Mixed/Hits/Copper Monks 1.wav"), ("Greatest Hits".into(), "Various Artists".into(), true));
            assert_ne!(lib.album_id("Tagged/Hits/Copper Monks 1.wav"), lib.album_id("Tagged/Hits/Lunar Sparrows 1.wav"));
            assert_eq!(lib.album_of("Tagged/Hits/Copper Monks 1.wav").1, "Copper Monks");
            assert_eq!(lib.albums(), 4);
            lib.assert_no_orphans();
        }

        #[test]
        fn untagged_files_take_numbers_and_titles_from_their_names() {
            let mut lib = Lib::new("names");
            for f in ["01 - First Light", "02. Second Wind", "1-03 Third Rail", "Untitled"] {
                lib.tagged(&format!("Rip/{f}.wav"), &[]);
            }
            lib.scan();
            let rows: Vec<(String, Option<i64>, Option<i64>, i64)> = lib
                .conn
                .prepare("SELECT title, disc_no, track_no, from_name FROM tracks ORDER BY path")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            assert_eq!(
                rows,
                vec![
                    ("First Light".into(), None, Some(1), 3),
                    ("Second Wind".into(), None, Some(2), 3),
                    ("Third Rail".into(), Some(1), Some(3), 7),
                    ("Untitled".into(), None, None, 1)
                ]
            );
            assert_eq!(lib.albums(), 1);
            assert_eq!(lib.album_of("Rip/Untitled.wav"), ("Rip".into(), "Unknown Artist".into(), false));
        }

        /// Write the database the previous version's scanner made of this library: schema
        /// 7, one album per (album artist or artist, title, folder), each album's values
        /// from the track scanned last, with the files' sizes and times as scanned.
        /// (album id, album artist, title, folder, its files, added) as the old scanner stored it.
        type OldAlbum<'a> = (i64, &'a str, &'a str, &'a str, &'a [&'a str], i64);

        fn old_state(lib: &mut Lib, albums: &[OldAlbum]) {
            let path = lib.dir.join("library.db");
            let conn = Connection::open(&path).unwrap();
            crate::db::migrate_to(&conn, 7).unwrap();
            let mut tid = 100;
            for (id, artist, title, folder, files, added) in albums {
                let key = format!("t:{}|{}|{}", artist.to_lowercase(), title.to_lowercase(), lib.p(folder).to_lowercase());
                conn.execute(
                    "INSERT INTO albums (id, key, title, album_artist, folder, added_at, first_seen) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
                    params![id, key, title, artist, lib.p(folder), added],
                )
                .unwrap();
                for f in *files {
                    let p = lib.p(&format!("{folder}/{f}"));
                    let meta = std::fs::metadata(&p).unwrap();
                    let mtime = meta.modified().unwrap().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
                    let (t, _) = crate::tags::read(Path::new(&p), false).unwrap();
                    conn.execute(
                        "INSERT INTO tracks (id, path, album_id, title, artist, disc_no, track_no, duration, mtime, size, added_at, codec)
                         VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7, ?8, ?9, 1, 'WAV')",
                        params![tid, p, id, t.title, t.artist, t.track_no, t.duration, mtime, meta.len() as i64],
                    )
                    .unwrap();
                    tid += 1;
                }
            }
            drop(conn);
            lib.conn = crate::db::open(&path).unwrap();
        }

        /// A library the previous version scanned (its compilation split in one album per
        /// artist, an album split by a featured credit, with plays, favourites and a
        /// playlist on them) is migrated, and the next scan reads the tags again in the
        /// background and regroups it: one compilation, one album; every play and playlist
        /// entry stays on its track (same ids), the favourites go with the
        /// albums, the "added" dates are the oldest, nothing is left orphaned.
        #[test]
        fn regrouping_an_old_library_keeps_every_piece_of_user_data() {
            let mut lib = Lib::new("regroup");
            for (f, a) in [("1.wav", "Mara Lind"), ("2.wav", "Theo Vance"), ("3.wav", "Ines Okafor")] {
                let n = &f[..1];
                lib.tagged(&format!("Comp/Summer/{f}"), &[(K::TrackArtist, a), (K::AlbumTitle, "Summer Hits"), (K::TrackTitle, a), (K::TrackNumber, n)]);
            }
            for (f, a) in [("1.wav", "Harbour Lights"), ("2.wav", "Harbour Lights feat. Mara Lind"), ("3.wav", "Harbour Lights")] {
                let n = &f[..1];
                lib.tagged(&format!("HL/Low Tide/{f}"), &[(K::TrackArtist, a), (K::AlbumTitle, "Low Tide"), (K::TrackTitle, &format!("Low {n}")), (K::TrackNumber, n)]);
            }
            old_state(
                &mut lib,
                &[
                    (1, "Mara Lind", "Summer Hits", "Comp/Summer", &["1.wav"], 3000),
                    (2, "Theo Vance", "Summer Hits", "Comp/Summer", &["2.wav"], 2000),
                    (3, "Ines Okafor", "Summer Hits", "Comp/Summer", &["3.wav"], 4000),
                    (4, "Harbour Lights", "Low Tide", "HL/Low Tide", &["1.wav", "3.wav"], 9000),
                    (5, "Harbour Lights feat. Mara Lind", "Low Tide", "HL/Low Tide", &["2.wav"], 1000),
                ],
            );
            let ids_before: Vec<i64> = lib.conn.prepare("SELECT id FROM tracks ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
            // The user's data, on the old albums and tracks.
            let comp2 = lib.id("Comp/Summer/2.wav").unwrap();
            let low2 = lib.id("HL/Low Tide/2.wav").unwrap();
            let pl = lib.history(comp2);
            crate::query::record_play(&lib.conn, low2).unwrap();
            lib.conn.execute("INSERT INTO favourite_albums VALUES (2, 50), (5, 70)", []).unwrap();
            let plays = lib.plays_total();
            // Migrated: same albums, nothing regrouped yet.
            assert_eq!(lib.albums(), 5);
            assert_eq!(lib.artist_page("Mara Lind"), (vec!["Summer Hits".to_owned()], vec!["Low Tide".to_owned()]), "as the old pages showed");
            let r = lib.scan_report(Options::default());
            assert_eq!((r.read, r.tags, r.removed, r.moved), (0, 6, 0, 0), "no file changed; the tags read again: {r:?}");
            // One compilation, one album.
            assert_eq!(lib.albums(), 2);
            let comp = lib.album_id("Comp/Summer/1.wav");
            assert_eq!(lib.album_of("Comp/Summer/3.wav"), ("Summer Hits".into(), "Various Artists".into(), true));
            assert_eq!(lib.album_id("Comp/Summer/3.wav"), comp);
            let low = lib.album_id("HL/Low Tide/1.wav");
            assert_eq!(lib.album_id("HL/Low Tide/2.wav"), low);
            assert_eq!(lib.album_of("HL/Low Tide/2.wav").1, "Harbour Lights");
            // Tracks and their history as they were.
            let ids_after: Vec<i64> = lib.conn.prepare("SELECT id FROM tracks ORDER BY id").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
            assert_eq!(ids_after, ids_before, "every track keeps its row");
            assert!(lib.has_history(comp2, pl));
            assert_eq!(lib.plays_total(), plays);
            // The favourites went with the albums; the dates are the oldest.
            assert!(crate::query::is_favourite_album(&lib.conn, comp).unwrap(), "a favourite part of the compilation");
            assert!(crate::query::is_favourite_album(&lib.conn, low).unwrap(), "the favourite featured split");
            let added = |id: i64| -> i64 { lib.conn.query_row("SELECT added_at FROM albums WHERE id = ?1", [id], |r| r.get(0)).unwrap() };
            assert_eq!(added(comp), 2000);
            assert_eq!(added(low), 1000);
            let fav_at: i64 = lib.conn.query_row("SELECT added_at FROM favourite_albums WHERE album_id = ?1", [low], |r| r.get(0)).unwrap();
            assert_eq!(fav_at, 70);
            // The artist pages after the fill.
            assert_eq!(lib.artist_page("Mara Lind"), (vec![], vec!["Low Tide".to_owned(), "Summer Hits".to_owned()]));
            assert_eq!(lib.artist_page("Harbour Lights").0, vec!["Low Tide"]);
            lib.assert_no_orphans();
            let tags_read: i64 = lib.conn.query_row("SELECT MIN(tags_read) FROM tracks", [], |r| r.get(0)).unwrap();
            assert_eq!(tags_read, TAGS_VERSION);
            // And it stays so.
            let r = lib.scan_report(Options::default());
            assert_eq!((r.read, r.tags, r.albums_changed), (0, 0, 0), "{r:?}");
            assert_eq!((lib.albums(), lib.album_id("Comp/Summer/1.wav")), (2, comp));
        }

        // ---- batches: a scan stopped and started again ends as one that was not ----------

        use crate::scan::scan_dump;

        /// A small library with every case grouping has: albums by bands, a compilation without
        /// an album artist, two albums of one title in one folder, sibling disc folders with a
        /// folder between them, disc subfolders, one MusicBrainz release in two folders not
        /// named for their discs, featured artists, an album artist tag on some tracks only,
        /// untagged "01 - Title" files, loose files in the root, a cover file.
        fn messy(lib: &Lib) {
            let t = |rel: &str, items: &[(K, &str)]| lib.tagged(rel, items);
            for b in 0..6 {
                let band = format!("Band {b}");
                for a in 0..2 {
                    let album = format!("Album {b}{a}");
                    for n in 1..=3 {
                        let (no, title) = (n.to_string(), format!("{album} {n}"));
                        let genre = if b % 2 == 0 { "Rock" } else { "Jazz; Soul" };
                        t(&format!("{band}/{album}/{n:02}.wav"), &[(K::TrackArtist, &band), (K::AlbumArtist, &band), (K::AlbumTitle, &album), (K::TrackTitle, &title), (K::TrackNumber, &no), (K::Genre, genre)]);
                    }
                }
            }
            for (n, a) in ["Mara Lind", "Theo Vance", "Ines Okafor"].iter().enumerate() {
                let no = (n + 1).to_string();
                t(&format!("Comp/Summer/{no}.wav"), &[(K::TrackArtist, a), (K::AlbumTitle, "Summer Hits"), (K::TrackTitle, a), (K::TrackNumber, &no)]);
            }
            for a in ["Copper Monks", "Lunar Sparrows"] {
                for n in 1..=2 {
                    let no = n.to_string();
                    t(&format!("Mixed/Hits/{a} {no}.wav"), &[(K::TrackArtist, a), (K::AlbumTitle, "Greatest Hits"), (K::TrackTitle, a), (K::TrackNumber, &no)]);
                }
            }
            for d in 1..=2 {
                for n in 1..=2 {
                    let (no, dn, title) = (n.to_string(), d.to_string(), format!("{d}-{n}"));
                    let tags = [(K::TrackArtist, "Atomic Tides"), (K::AlbumArtist, "Atomic Tides"), (K::AlbumTitle, "Live"), (K::TrackTitle, title.as_str()), (K::TrackNumber, &no), (K::DiscNumber, &dn)];
                    t(&format!("AT/Live CD{d}/{no}.wav"), &tags);
                    let tags = [(K::TrackArtist, "Atomic Tides"), (K::AlbumArtist, "Atomic Tides"), (K::AlbumTitle, "Double"), (K::TrackTitle, title.as_str()), (K::TrackNumber, &no), (K::DiscNumber, &dn)];
                    t(&format!("AT/Double/Disc {d}/{no}.wav"), &tags);
                }
            }
            t("AT/Live At Home/1.wav", &[(K::TrackArtist, "Atomic Tides"), (K::AlbumTitle, "Live At Home"), (K::TrackTitle, "Home"), (K::TrackNumber, "1")]);
            for (part, n, date) in [("Part A", "1", "2001"), ("Part A", "2", "2001"), ("Part B", "3", "2001-04-02")] {
                t(&format!("MB/{part}/{n}.wav"), &[(K::TrackArtist, "Glass Owls"), (K::AlbumArtist, "Glass Owls"), (K::AlbumTitle, "Spread"), (K::TrackTitle, n), (K::TrackNumber, n), (K::MusicBrainzReleaseId, "mb-spread"), (K::RecordingDate, date)]);
            }
            t("HL/Low Tide/1.wav", &[(K::TrackArtist, "Harbour Lights"), (K::AlbumTitle, "Low Tide"), (K::TrackTitle, "Low 1"), (K::TrackNumber, "1")]);
            t("HL/Low Tide/2.wav", &[(K::TrackArtist, "Harbour Lights feat. Mara Lind"), (K::AlbumTitle, "Low Tide"), (K::TrackTitle, "Low 2"), (K::TrackNumber, "2")]);
            t("HL/Low Tide/3.wav", &[(K::TrackArtist, "Harbour Lights"), (K::AlbumArtist, "Harbour Lights"), (K::AlbumTitle, "Low Tide"), (K::TrackTitle, "Low 3"), (K::TrackNumber, "3")]);
            for f in ["01 - First Light", "02. Second Wind", "Untitled"] {
                t(&format!("Rip/{f}.wav"), &[]);
            }
            t("loose one.wav", &[(K::TrackArtist, "Solo"), (K::TrackTitle, "Loose")]);
            let img = image::RgbImage::from_fn(48, 48, |x, y| image::Rgb([x as u8 * 5, y as u8 * 5, 120]));
            img.save(lib.music().join("Band 0/Album 00/cover.png")).unwrap();
        }

        /// The user's data on a scanned library: plays, favourites, a playlist (an
        /// ordinary one and a smart one), the queue.
        fn user_data(lib: &Lib) {
            let id = |rel: &str| lib.id(rel).unwrap_or_else(|| panic!("{rel}"));
            for rel in ["Band 1/Album 10/01.wav", "Comp/Summer/2.wav", "AT/Live CD2/1.wav", "Rip/Untitled.wav"] {
                crate::query::record_play(&lib.conn, id(rel)).unwrap();
            }
            crate::query::toggle_favourite_track(&lib.conn, id("HL/Low Tide/2.wav")).unwrap();
            for rel in ["Band 1/Album 10/01.wav", "HL/Low Tide/2.wav", "Band 3/Album 31/02.wav"] {
                crate::query::toggle_favourite_album(&lib.conn, lib.album_id(rel)).unwrap();
            }
            let pl = crate::query::create_playlist(&lib.conn, "mix").unwrap();
            let ids: Vec<i64> = ["Band 1/Album 10/01.wav", "Band 3/Album 31/01.wav", "Comp/Summer/1.wav", "Band 4/Album 40/02.wav"].iter().map(|r| id(r)).collect();
            crate::query::add_to_playlist(&lib.conn, pl, &ids).unwrap();
            crate::query::create_smart_playlist(&lib.conn, "played", r#"{"v":1,"match":"all","rules":[{"field":"plays","op":"at_least","value":1}]}"#).unwrap();
            lib.conn.execute_batch(&format!("INSERT INTO queue_items (position, track_id) VALUES (0, {}), (1, {});", ids[1], ids[3])).unwrap();
            // Dates the library had, so a date kept is told from one stamped anew.
            lib.conn.execute("UPDATE albums SET added_at = 1000 + id, first_seen = 1000 + id, added_source = NULL", []).unwrap();
            lib.conn.execute("UPDATE tracks SET added_at = 100 + id", []).unwrap();
        }

        /// The library as it stands, as a file to start each run from.
        fn snapshot(lib: &Lib, name: &str) -> PathBuf {
            let p = lib.dir.join(format!("{name}.db"));
            let _ = std::fs::remove_file(&p);
            lib.conn.execute_batch(&format!("VACUUM INTO '{}'", p.to_string_lossy().replace('\'', "''"))).unwrap();
            p
        }

        /// What a scan to the end makes of `snap` and the files as they are now: in one batch
        /// (the reference, as every scan used to be), or `batch` files at a time, stopped after
        /// every `stop_every` batches and started again until it finishes. The dump, how many
        /// times each file was read, the runs it took, and whether the last said it resumed.
        #[allow(clippy::type_complexity)]
        fn run(lib: &Lib, snap: &Path, name: &str, batch: usize, stop_every: Option<usize>) -> (Vec<(&'static str, String)>, HashMap<PathBuf, usize>, usize, bool) {
            let path = lib.dir.join(format!("{name}.db"));
            for ext in ["", "-wal", "-shm"] {
                let _ = std::fs::remove_file(format!("{}{ext}", path.display()));
            }
            std::fs::copy(snap, &path).unwrap();
            let mut conn = crate::db::open(&path).unwrap();
            let ids_up_to: i64 = conn.query_row("SELECT COALESCE(MAX(id), 0) FROM tracks", [], |r| r.get(0)).unwrap();
            let since = crate::db::now_ms();
            scan_dump_reads_clear(lib);
            let mut runs = 0;
            let mut resumed = false;
            let mut covers_only = false;
            let mut all_reads: HashMap<PathBuf, usize> = HashMap::new();
            loop {
                runs += 1;
                assert!(runs < 400, "{name}: the scan never finishes");
                let cancel = Arc::new(AtomicBool::new(false));
                let c = cancel.clone();
                let progress = move |p: Progress| {
                    if stop_every.is_some_and(|k| p.batches >= k) {
                        c.store(true, Ordering::Relaxed);
                    }
                };
                let opts = Options { cancel: Some(cancel), batch_files: Some(batch), ..Default::default() };
                let r = scan_with(&mut conn, &lib.art, &[lib.music()], opts, &progress).unwrap();
                let reads = super::reads_under(&lib.music());
                for (p, n) in &reads {
                    *all_reads.entry(p.clone()).or_default() += n;
                }
                // A run after one stopped in its covers only looks at those covers: it resumes
                // nothing (the files were all read), so it says nothing of resuming.
                if !covers_only {
                    resumed = r.resumed;
                }
                covers_only = r.covers_cut && !r.interrupted;
                if !r.interrupted && !r.covers_cut {
                    let state: i64 = conn.query_row("SELECT COUNT(*) FROM scan_state", [], |r| r.get(0)).unwrap();
                    assert_eq!(state, 0, "{name}: a scan that finished leaves nothing to resume");
                    break;
                }
            }
            (scan_dump::dump(&conn, since, ids_up_to), all_reads, runs, resumed)
        }

        fn scan_dump_reads_clear(lib: &Lib) {
            super::reads_under(&lib.music());
        }

        /// Every file is read exactly once, whatever the stops.
        fn read_once(reads: &HashMap<PathBuf, usize>, files: usize, case: &str) {
            let twice: Vec<_> = reads.iter().filter(|(_, n)| **n > 1).collect();
            assert!(twice.is_empty(), "{case}: read again: {twice:?}");
            assert_eq!(reads.len(), files, "{case}: every file read");
        }

        fn audio_files(dir: &Path) -> usize {
            let mut n = 0;
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    n += audio_files(&p);
                } else if is_audio(&p) {
                    n += 1;
                }
            }
            n
        }

        /// A first scan, stopped after every batch (and after every second one), for several batch
        /// sizes: in the end the same library as the one scanned in one go, row for row, albums
        /// dated by their files alike, every file read once; and the runs after the first say they
        /// resume.
        #[test]
        fn a_first_scan_stopped_after_every_batch_ends_as_one_that_was_not() {
            let lib = Lib::new("batches-first");
            messy(&lib);
            let files = audio_files(&lib.music());
            let empty = snapshot(&lib, "empty");
            let (want, reads, runs, _) = run(&lib, &empty, "reference", usize::MAX, None);
            assert_eq!(runs, 1);
            read_once(&reads, files, "reference");
            assert!(want.iter().any(|(w, rows)| *w == "albums" && rows.contains("Various Artists")), "the compilation is one");
            for (batch, every) in [(1, Some(1)), (3, Some(1)), (4, Some(2)), (7, Some(1)), (2, None)] {
                let case = format!("batches of {batch}, stopped every {every:?}");
                let (got, reads, runs, resumed) = run(&lib, &empty, &format!("b{batch}"), batch, every);
                scan_dump::assert_same(&want, &got, &case);
                read_once(&reads, files, &case);
                if every.is_some() {
                    assert!(runs > 3 && resumed, "{case}: {runs} runs, resumed {resumed}");
                }
            }
        }

        /// The same for a rescan of a library with the user's data on it, after a reorganisation:
        /// folders moved and renamed (one only in letter case), a file renamed, retags that regroup
        /// albums (an album artist dropped, a MusicBrainz id added), files and a whole album
        /// removed, an album moved and re-encoded (no file matches: it takes over the date by its
        /// name), two copies of one file (which match nothing), a new album. Every play, favourite,
        /// playlist entry and the queue end on the same tracks as in one go; the tracks
        /// that moved keep their ids.
        #[test]
        fn a_rescan_with_moves_retags_and_removals_stopped_after_every_batch_ends_as_one() {
            let mut lib = Lib::new("batches-rescan");
            messy(&lib);
            lib.scan();
            user_data(&lib);
            let base = snapshot(&lib, "base");
            // The reorganisation.
            lib.mv("Band 1/Album 10", "Moved/Band 1 - Album 10");
            lib.mv("Band 3/Album 31/02.wav", "Band 3/Album 31/02 - Renamed.wav");
            lib.mv("Band 4", "band 4 tmp");
            lib.mv("band 4 tmp", "BAND 4");
            for n in 1..=3 {
                let (no, title) = (n.to_string(), format!("Album 20 {n}"));
                lib.tagged(&format!("Band 2/Album 20/{n:02}.wav"), &[(K::TrackArtist, "Band 2"), (K::AlbumArtist, "Band 2"), (K::AlbumTitle, "Album 20"), (K::TrackTitle, &title), (K::TrackNumber, &no), (K::MusicBrainzReleaseId, "mb-twenty")]);
            }
            lib.tagged("HL/Low Tide/3.wav", &[(K::TrackArtist, "Harbour Lights"), (K::AlbumTitle, "Low Tide"), (K::TrackTitle, "Low 3"), (K::TrackNumber, "3")]);
            std::fs::remove_file(lib.p("Band 5/Album 50/02.wav")).unwrap();
            std::fs::remove_dir_all(lib.p("Band 5/Album 51")).unwrap();
            // Re-encoded (other durations) and moved: nothing matches one by one.
            for n in 1..=3 {
                std::fs::remove_file(lib.p(&format!("Band 0/Album 01/{n:02}.wav"))).unwrap();
                let (no, title) = (n.to_string(), format!("Album 01 {n}"));
                lib.tagged(&format!("Band 0/Album 01 (FLAC)/track {n:02} re-encoded.wav"), &[(K::TrackArtist, "Band 0"), (K::AlbumArtist, "Band 0"), (K::AlbumTitle, "Album 01"), (K::TrackTitle, &title), (K::TrackNumber, &no)]);
            }
            lib.mv("Comp/Summer/1.wav", "Copies/X/1.wav");
            std::fs::create_dir_all(lib.p("Copies/Y")).unwrap();
            std::fs::copy(lib.p("Copies/X/1.wav"), lib.p("Copies/Y/1.wav")).unwrap();
            for n in 1..=2 {
                let no = n.to_string();
                lib.tagged(&format!("New/Fresh/{no}.wav"), &[(K::TrackArtist, "New Band"), (K::AlbumArtist, "New Band"), (K::AlbumTitle, "Fresh"), (K::TrackTitle, &no), (K::TrackNumber, &no)]);
            }
            let (want, _, _, _) = run(&lib, &base, "reference", usize::MAX, None);
            let moved = want.iter().find(|(w, _)| *w == "track ids kept").unwrap();
            assert!(moved.1.contains("Moved") && moved.1.contains("02 - Renamed.wav"), "the moves kept their rows");
            let favs = &want.iter().find(|(w, _)| *w == "favourite albums").unwrap().1;
            assert_eq!(favs.lines().count(), 3, "every favourite album kept: {favs}");
            for (batch, every) in [(1, Some(1)), (2, Some(1)), (3, Some(2)), (5, None)] {
                let case = format!("rescan, batches of {batch}, stopped every {every:?}");
                let (got, reads, runs, _) = run(&lib, &base, &format!("r{batch}"), batch, every);
                scan_dump::assert_same(&want, &got, &case);
                // Files that could be a moved track, and the folders tracks left, wait for the
                // end; every other file is read once.
                let twice: Vec<_> = reads.iter().filter(|(p, n)| **n > 1 && !could_wait(&lib, p)).collect();
                assert!(twice.is_empty(), "{case}: read again: {twice:?}");
                assert!(every.is_none() || runs >= 2, "{case}: {runs} runs");
            }
        }

        /// The files that a rescan holds back to the end (their folder lost a track, or they
        /// may be one moved): read again by each run that stops before the end.
        fn could_wait(lib: &Lib, p: &Path) -> bool {
            let rel = p.strip_prefix(lib.music()).unwrap().to_string_lossy().replace('\\', "/");
            ["Moved/", "Band 3/Album 31/", "BAND 4/", "Copies/", "Band 0/Album 01", "Band 5/Album 50/", "Comp/Summer/"].iter().any(|w| rel.starts_with(w))
        }

        /// A first import stopped half-way keeps what it wrote (and says it is to be resumed),
        /// and dates its albums by their files: the next run resumes, reads only the rest, and
        /// ends with every album dated by its files, none removed.
        #[test]
        fn a_stopped_first_import_keeps_its_batches_and_is_resumed() {
            let mut lib = Lib::new("batches-resume");
            messy(&lib);
            let cancel = Arc::new(AtomicBool::new(false));
            let c = cancel.clone();
            let progress = move |p: Progress| {
                if p.batches >= 3 {
                    c.store(true, Ordering::Relaxed);
                }
            };
            let roots = vec![lib.music()];
            let r = scan_with(&mut lib.conn, &lib.art, &roots, Options { cancel: Some(cancel), batch_files: Some(5), ..Default::default() }, &progress).unwrap();
            assert!(r.interrupted && !r.resumed && r.batches == 3, "{r:?}");
            let first = lib.tracks();
            assert!(first >= 15 && (first as usize) < audio_files(&lib.music()), "{first} tracks in after three batches");
            let (when, first_import): (i64, bool) = lib.conn.query_row("SELECT started_at, first_import FROM scan_state", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
            assert!(first_import && when > 1_700_000_000_000);
            super::reads_under(&lib.music());
            let r = scan_with(&mut lib.conn, &lib.art, &roots, Options::default(), &|_| {}).unwrap();
            assert!(r.resumed && !r.interrupted && r.removed == 0, "{r:?}");
            assert_eq!(r.read, audio_files(&lib.music()) - first as usize, "only the rest is read");
            assert!(super::reads_under(&lib.music()).values().all(|n| *n == 1));
            let undated: i64 = lib.conn.query_row("SELECT COUNT(*) FROM albums WHERE added_source IS NOT 'files'", [], |r| r.get(0)).unwrap();
            assert_eq!(undated, 0, "a first import's albums are dated by their files");
            // Dated by the files: the earliest of them, not the scan.
            let (added, born): (i64, i64) = lib
                .conn
                .query_row("SELECT a.added_at, a.first_seen FROM albums a WHERE a.title = 'Album 00'", [], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap();
            let file = std::fs::metadata(lib.p("Band 0/Album 00/01.wav")).unwrap();
            let created = file.created().or_else(|_| file.modified()).unwrap().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
            assert!(added <= created && added <= born, "{added} {created} {born}");
            assert_eq!(lib.conn.query_row("SELECT COUNT(*) FROM scan_state", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
            // Later scans stamp new albums as before: first seen now, not by their files.
            lib.age_all();
            lib.tagged("Later/New/1.wav", &[(K::TrackArtist, "Later"), (K::AlbumTitle, "New"), (K::TrackTitle, "x")]);
            lib.scan();
            let (added, source): (i64, Option<String>) = lib.conn.query_row("SELECT added_at, added_source FROM albums WHERE title = 'New'", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
            assert!(added > crate::db::now_ms() - 60_000 && source.is_none());
            assert_eq!(lib.added("Album 00"), 1000, "and the import's dates stay");
        }

        /// A stopped scan removes nothing: the guard and the prune look at a whole scan only.
        #[test]
        fn a_stopped_scan_removes_nothing() {
            let mut lib = Lib::new("batches-noprune");
            messy(&lib);
            lib.scan();
            let before = lib.tracks();
            std::fs::remove_dir_all(lib.p("Band 5")).unwrap();
            for n in 0..4 {
                lib.tagged(&format!("Added/A{n}/1.wav"), &[(K::TrackArtist, "Added"), (K::AlbumTitle, &format!("A{n}")), (K::TrackTitle, "x")]);
            }
            let cancel = Arc::new(AtomicBool::new(false));
            let c = cancel.clone();
            let roots = vec![lib.music()];
            let r = scan_with(&mut lib.conn, &lib.art, &roots, Options { cancel: Some(cancel), batch_files: Some(1), ..Default::default() }, &move |p: Progress| {
                if p.batches >= 1 {
                    c.store(true, Ordering::Relaxed);
                }
            })
            .unwrap();
            assert!(r.interrupted && r.removed == 0, "{r:?}");
            assert_eq!(lib.tracks(), before + 1, "one new album written, nothing removed");
            let r = lib.scan_report(Options::default());
            assert!(r.resumed && r.removed == 6, "{r:?}");
        }

        /// On a slow disk the library fills in while it is read: the first batches are written
        /// (and told) long before the last file is read, and the progress names what it waits on.
        #[test]
        fn on_a_slow_disk_albums_come_in_while_the_rest_is_read() {
            let mut lib = Lib::new("batches-slow");
            messy(&lib);
            let files = audio_files(&lib.music());
            let seen: Mutex<Vec<Progress>> = Mutex::new(Vec::new());
            let progress = |p: Progress| seen.lock().unwrap().push(p);
            let opts = Options { slow_disk: Some(Duration::from_millis(15)), ..Default::default() };
            let t0 = Instant::now();
            let roots = vec![lib.music()];
            let r = scan_with(&mut lib.conn, &lib.art, &roots, opts, &progress).unwrap();
            assert_eq!(r.read, files);
            assert!(t0.elapsed() >= Duration::from_millis(15 * files as u64), "the disk was slow");
            let seen = seen.into_inner().unwrap();
            let early = seen.iter().find(|p| p.batches >= 1).expect("a batch was told");
            assert!(early.phase == Phase::Reading && early.done < files / 2 && early.albums >= 1, "{early:?}");
            assert!(r.batches >= 3, "{r:?}");
            assert!(seen.iter().any(|p| p.looking && p.phase == Phase::Reading), "read while the walk went on");
            let last = seen.iter().rev().find(|p| p.phase == Phase::Reading).unwrap();
            assert_eq!((last.done, last.total), (files, files), "{last:?}");
        }
    }

    #[test]
    fn album_key_prefers_musicbrainz() {
        let mut t = TrackTags { album: Some("X".into()), artist: Some("Y".into()), ..Default::default() };
        t.artists = vec![Credit::new("Y", false)];
        let k1 = album_key(&t, Path::new("M:/a/01.flac"));
        assert_eq!(k1, "t:y|x|m:/a");
        t.mb_album_id = Some("ABC".into());
        assert_eq!(album_key(&t, Path::new("M:/a/01.flac")), "mb:abc");
    }
}

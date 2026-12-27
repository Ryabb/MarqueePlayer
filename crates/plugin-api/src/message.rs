//! The messages (docs/writing-plugins.md, "Events and actions"). The app sends one [`Event`]
//! at a time and the plugin answers each with a [`Reply`]: JSON objects tagged by `type`.
//! Nothing is waited for: a timer comes back later as [`Event::Timer`], a request's answer as
//! [`Event::HttpDone`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What the app tells a plugin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    /// The first event, once the module is loaded.
    Started { api: u32 },
    /// The last, before the app quits or the plugin is turned off; events still waiting are not
    /// sent.
    Stopping,
    /// The language the app shows (BCP 47: `en-GB`, `fr`, `zh-Hans`), for a plugin to write
    /// its own text in: after `started`, and whenever it is changed.
    LanguageChanged { language: String },
    Timer { id: String },
    HttpDone { id: String, result: HttpResult },
    /// Signed in to a music server, to another, or signed out (`None`); also sent after
    /// `started` when signed in.
    ServerChanged { server: Option<ServerInfo> },
    /// The hosts the user typed and allowed it in Settings (`host` or `host:port`), after
    /// `started`; a change starts the plugin again. Only to a plugin whose manifest has
    /// `user_network`.
    HostsChanged { hosts: Vec<String> },
    /// A track started playing (an internet radio station is never told). Only with the
    /// `listening` permission, as are the three below.
    TrackStarted { track: TrackInfo },
    /// The track was listened to long enough to count as a play (the rule plays are counted
    /// and scrobbled by).
    PlayCounted { track: TrackInfo },
    Paused,
    Resumed,
    /// One of its pages was opened (from the sidebar, or Back and Forward to it): what it shows
    /// is up to date only once the plugin shows it again.
    PageOpened { page: String },
    /// A button of a page was pressed; `page` is [`SEARCH`] for one of its section of Search,
    /// [`QUEUE`] for its button in the queue panel, [`PLAYER`] for its button on the player bar.
    Pressed { page: String, id: String },
    /// Enter was pressed in a field of a page: what it held, at most
    /// [`MAX_VALUE`](crate::ui::MAX_VALUE) characters.
    Submitted { page: String, id: String, value: String },
    /// A switch of a page was turned, to `on`.
    Toggled { page: String, id: String, on: bool },
    /// The user chose one of its entries (`[[controls]]` with `place = "song"`) in the menu of
    /// a song: its `id`, and the song. A press of its own, as `pressed` is.
    MenuChosen { id: String, track: TrackInfo },
    /// The user chose one of its entries in the menu of an album, an artist or a playlist
    /// (`place`: `album`, `artist`, `playlist`): its `id`, the `name`, the music server's ID of
    /// an album it has, and its songs in order (an artist's most played first), the first
    /// [`MAX_CHOSEN`]. A press, as `menu_chosen` is.
    SongsChosen { id: String, place: String, name: String, #[serde(default, skip_serializing_if = "Option::is_none")] remote_id: Option<String>, tracks: Vec<TrackInfo> },
    /// An artist's page was opened, or was open when the plugin started: the artist's key, its
    /// name, and its albums as the page shows them, which the plugin may arrange
    /// ([`Action::ArrangeArtist`]). Only with the `library` permission.
    ArtistOpened { artist: String, name: String, albums: Vec<AlbumInfo> },
    /// What is searched for, once typing has stopped: 2 to [`MAX_QUERY`] characters, and none
    /// with operators (`year:1990s`), which search the library by rules; empty when the search
    /// is cleared or becomes one of those. The plugin may answer with its section of the results
    /// ([`Action::ShowSearch`]). Only with the `search` permission.
    Searched { query: String },
    /// The queue as it is now: after `started`, and whenever one of these changes (several
    /// changes at once are told as one). `queue` changes only when the queue is replaced or
    /// cleared, not when it is added to, moved or skipped in; `ahead` is the tracks after the
    /// current one, in the order they play; `repeat`, whether Repeat is on, so the queue does
    /// not run out; `current`, the track playing from it, if any; `upcoming`, the music
    /// server's IDs of the tracks ahead that have one, in the order they play, of the first
    /// [`MAX_AHEAD`] ahead. Never told while a radio station plays. Only with the `queue`
    /// permission.
    QueueChanged { queue: u64, ahead: u32, repeat: bool, #[serde(default)] current: Option<TrackInfo>, #[serde(default)] upcoming: Vec<String> },
    /// The answer to a [`Action::QueueAdd`]: for which `queue`, how many of its songs were
    /// added, and the IDs the library does not have, which were left out.
    QueueAdded { queue: u64, added: u32, #[serde(default)] missing: Vec<String> },
    /// An action of the plugin's last reply was not carried out: its `type`, and why. Not sent
    /// for a request `http_done` answers (only for an `http` action that cannot be read), nor
    /// for the reply to a `refused`.
    Refused { action: String, why: String },
    /// An event of a later app than the plugin was built for, which it may leave unanswered.
    /// The app never sends this one; it is what any other `type` reads as.
    #[serde(other)]
    Unknown,
}

impl Event {
    /// What only a plugin allowed `listening` is told.
    pub fn is_listening(&self) -> bool {
        matches!(self, Event::TrackStarted { .. } | Event::PlayCounted { .. } | Event::Paused | Event::Resumed)
    }

    /// What only a plugin allowed `library` is told.
    pub fn is_library(&self) -> bool {
        matches!(self, Event::ArtistOpened { .. })
    }

    /// What only a plugin allowed `search` is told.
    pub fn is_search(&self) -> bool {
        matches!(self, Event::Searched { .. })
    }

    /// What only a plugin allowed `queue` is told.
    pub fn is_queue(&self) -> bool {
        matches!(self, Event::QueueChanged { .. } | Event::QueueAdded { .. })
    }
}

/// A `queue_add` adds at most this many songs.
pub const MAX_QUEUE_ADD: usize = 50;
/// Nor any while this many tracks or more are ahead; `queue_changed` names the songs of this
/// many ahead at most.
pub const MAX_AHEAD: usize = 100;
/// `songs_chosen` gives the first this many songs.
pub const MAX_CHOSEN: usize = 100;
/// The longest song ID, in characters.
pub const MAX_REMOTE_ID: usize = 200;

/// A `queue_add`'s IDs as the app looks them up: 1 to [`MAX_QUEUE_ADD`], each 1 to
/// [`MAX_REMOTE_ID`] characters without a control character; one given twice is kept where it
/// first is.
pub fn prepare_remote_ids(ids: &mut Vec<String>) -> Result<(), String> {
    if ids.is_empty() || ids.len() > MAX_QUEUE_ADD {
        return Err(format!("1 to {MAX_QUEUE_ADD} songs at a time"));
    }
    if let Some(id) = ids.iter().find(|id| id.is_empty() || id.chars().count() > MAX_REMOTE_ID || id.chars().any(char::is_control)) {
        return Err(format!("not a song ID: {:?}", crate::label(id, 64)));
    }
    let mut seen = std::collections::BTreeSet::new();
    ids.retain(|id| seen.insert(id.clone()));
    Ok(())
}

/// The `page` of a press, Enter or turn in a plugin's section of Search: not a key, so no
/// page of a manifest is named so.
pub const SEARCH: &str = "$search";
/// The `page` of a press of its button in the queue panel (`[[controls]]`, `place = "queue"`).
pub const QUEUE: &str = "$queue";
/// The `page` of a press of its button on the player bar (`place = "player"`).
pub const PLAYER: &str = "$player";

/// The longest query told, in characters.
pub const MAX_QUERY: usize = 100;

/// An album of an artist's page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AlbumInfo {
    /// The library's ID.
    pub id: i64,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year: Option<String>,
    /// Its MusicBrainz release types, the primary first, joined with "; " ("album; live").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_type: Option<String>,
    /// An album of another artist, which this one is credited on.
    #[serde(default)]
    pub appears: bool,
}

/// A section of an artist's page: its title and its albums, by ID, in order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AlbumGroup {
    pub title: String,
    pub albums: Vec<i64>,
}

/// An artist page has at most this many sections.
pub const MAX_GROUPS: usize = 16;
/// Its sections name at most this many albums, all together.
pub const MAX_ARRANGED: usize = 2000;

/// Sections as the app may draw them: at most [`MAX_GROUPS`], naming at most [`MAX_ARRANGED`]
/// albums, each titled; their titles as [`label`](crate::label) has them.
pub fn prepare_groups(groups: &mut [AlbumGroup]) -> Result<(), String> {
    if groups.len() > MAX_GROUPS {
        return Err(format!("more than {MAX_GROUPS} sections"));
    }
    if groups.iter().map(|g| g.albums.len()).sum::<usize>() > MAX_ARRANGED {
        return Err(format!("more than {MAX_ARRANGED} albums"));
    }
    for g in groups {
        g.title = crate::label(&g.title, 60);
        if g.title.is_empty() {
            return Err("a section without a title".into());
        }
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackInfo {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    /// Seconds.
    pub duration: f64,
    /// The library's ID; 0 for a file played from outside the library.
    pub library_id: i64,
    /// The music server's ID, for a server's track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_id: Option<String>,
}

/// The signed-in music server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerInfo {
    /// `subsonic` or `plex`.
    pub kind: String,
    /// Its address, given only to a plugin allowed `$server`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum HttpMethod {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

impl HttpMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            HttpMethod::Get => "GET",
            HttpMethod::Post => "POST",
            HttpMethod::Put => "PUT",
            HttpMethod::Patch => "PATCH",
            HttpMethod::Delete => "DELETE",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HttpRequest {
    pub id: String,
    pub method: HttpMethod,
    /// `https://`, or `http://` (a home server often has no certificate), to a granted host.
    pub url: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// Seconds, 1 to 300; 30 when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HttpResult {
    Ok { status: u16, headers: BTreeMap<String, String>, body: String },
    /// Never sent: not allowed (the host, the local network, too many waiting), or malformed.
    Refused { why: String },
    /// Sent, and no answer: timed out, no connection, or a body that is not text.
    Failed { why: String },
}

/// What a plugin asks of the app.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    Http(HttpRequest),
    /// Fires once after `after` milliseconds, then every `every` if given; the same ID replaces
    /// the timer.
    SetTimer { id: String, after: u64, #[serde(default, skip_serializing_if = "Option::is_none")] every: Option<u64> },
    CancelTimer { id: String },
    /// A short message at the bottom of the window.
    Notify { text: String },
    /// What one of its pages (`[[pages]]`) shows, in place of what it showed.
    ShowPage { page: String, #[serde(default)] children: Vec<crate::ui::Node> },
    /// One of its pages opened on screen, as its sidebar entry would: only in answer to a
    /// `pressed`, `submitted`, `menu_chosen` or `songs_chosen` of its own, so that it cannot
    /// take the screen by itself.
    OpenPage { page: String },
    /// The sections of an artist's page, from the albums `artist_opened` gave; those it leaves
    /// out stay in the page's own. Only with the `library` permission.
    ArrangeArtist { artist: String, sections: Vec<AlbumGroup> },
    /// Its section of Search's results for `query`, as `searched` told it, under the library's:
    /// dropped when something else is searched by then. Only with the `search` permission.
    ShowSearch { query: String, #[serde(default)] children: Vec<crate::ui::Node> },
    /// Songs added to the end of the queue, by the music server's IDs (as
    /// [`TrackInfo::remote_id`] has them), while it is the `queue` that `queue_changed` told:
    /// 1 to [`MAX_QUEUE_ADD`], those the library does not have left out. It never starts
    /// playback. Answered with `queue_added`, or `refused`. Only with the `queue` permission.
    QueueAdd { queue: u64, remote_ids: Vec<String> },
    /// Songs played in place of the queue, from the first, by the music server's IDs, as the
    /// user's playing a list of them would: only in answer to a `pressed`, `submitted`,
    /// `menu_chosen` or `songs_chosen` of its own, so that it never starts playback by itself. 1 to [`MAX_QUEUE_ADD`], those the
    /// library does not have left out; with none left the queue is not touched. Answered with
    /// `queue_added` for the queue it then is, or `refused`. Only with the `queue` permission.
    QueuePlay { remote_ids: Vec<String> },
    /// One of its buttons (`[[controls]]`) shown on, as a switch is, or off.
    SetControl { id: String, on: bool },
}

/// A plugin's answer to an event, read action by action ([`Reply::parse`]).
#[derive(Debug, Default, PartialEq)]
pub struct Reply {
    pub actions: Vec<Action>,
    /// The actions that could not be read: their `type` (`?` without one) and why. The others
    /// still run.
    pub refused: Vec<(String, String)>,
}

pub const MAX_ACTIONS: usize = 256;

impl Reply {
    /// An empty answer is an empty reply.
    pub fn parse(bytes: &[u8]) -> Result<Reply, String> {
        if bytes.iter().all(u8::is_ascii_whitespace) {
            return Ok(Reply::default());
        }
        #[derive(Deserialize)]
        struct Loose {
            #[serde(default)]
            actions: Vec<Value>,
        }
        let loose: Loose = serde_json::from_slice(bytes).map_err(|e| format!("a reply that is not JSON: {e}"))?;
        if loose.actions.len() > MAX_ACTIONS {
            return Err(format!("more than {MAX_ACTIONS} actions in one reply"));
        }
        let mut reply = Reply::default();
        for a in loose.actions {
            let kind = a.get("type").and_then(Value::as_str).map_or_else(|| "?".into(), |s| crate::label(s, 32));
            match serde_json::from_value(a) {
                Ok(action) => reply.actions.push(action),
                Err(e) => reply.refused.push((kind, crate::label(&e.to_string(), 200))),
            }
        }
        Ok(reply)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_are_tagged_by_type() {
        assert_eq!(serde_json::to_string(&Event::Started { api: 1 }).unwrap(), r#"{"type":"started","api":1}"#);
        assert_eq!(serde_json::to_string(&Event::Stopping).unwrap(), r#"{"type":"stopping"}"#);
        let language = Event::LanguageChanged { language: "fr".into() };
        assert_eq!(serde_json::to_string(&language).unwrap(), r#"{"type":"language_changed","language":"fr"}"#);
        let toggled = Event::Toggled { page: "picks".into(), id: "new-only".into(), on: true };
        assert_eq!(serde_json::to_string(&toggled).unwrap(), r#"{"type":"toggled","page":"picks","id":"new-only","on":true}"#);
        let searched = Event::Searched { query: "aardvark".into() };
        assert_eq!(serde_json::to_string(&searched).unwrap(), r#"{"type":"searched","query":"aardvark"}"#);
        assert!(searched.is_search() && !searched.is_library() && !crate::valid_key(SEARCH));
        let queue = Event::QueueChanged { queue: 3, ahead: 1, repeat: false, current: None, upcoming: vec!["c3".into()] };
        assert_eq!(serde_json::to_string(&queue).unwrap(), r#"{"type":"queue_changed","queue":3,"ahead":1,"repeat":false,"current":null,"upcoming":["c3"]}"#);
        assert!(queue.is_queue() && !queue.is_listening() && !searched.is_queue());
        let r = Reply::parse(br#"{"actions": [{"type": "show_search", "query": "aardvark", "children": [{"kind": "text", "text": "x"}]}]}"#).unwrap();
        assert!(matches!(&r.actions[..], [Action::ShowSearch { query, children }] if query == "aardvark" && children.len() == 1));
    }

    #[test]
    fn what_a_later_app_sends_still_reads() {
        // A type this version does not know, and a known one with a field it does not.
        assert_eq!(serde_json::from_str::<Event>(r#"{"type": "lyrics_shown", "line": 3}"#).unwrap(), Event::Unknown);
        assert_eq!(serde_json::from_str::<Event>(r#"{"type": "timer", "id": "poll", "late": true}"#).unwrap(), Event::Timer { id: "poll".into() });
    }

    #[test]
    fn a_reply_runs_the_actions_it_can_read() {
        let r = Reply::parse(br#"{"actions": [
            {"type": "notify", "text": "Hello"},
            {"type": "teleport", "where": "moon"},
            {"type": "set_timer", "id": "poll", "after": 3000, "every": 3000},
            {"type": "cancel_timer"}
        ]}"#).unwrap();
        assert_eq!(r.actions, [Action::Notify { text: "Hello".into() }, Action::SetTimer { id: "poll".into(), after: 3000, every: Some(3000) }]);
        assert_eq!(r.refused.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["teleport", "cancel_timer"]);
    }

    #[test]
    fn an_empty_reply_is_nothing_to_do_and_garbage_is_an_error() {
        assert_eq!(Reply::parse(b"").unwrap(), Reply::default());
        assert_eq!(Reply::parse(b"{}").unwrap(), Reply::default());
        assert!(Reply::parse(b"{\"actions\": ").is_err());
    }

    #[test]
    fn an_artist_page_is_arranged_in_titled_sections() {
        let r = Reply::parse(br#"{"actions": [{"type": "arrange_artist", "artist": "a:mara lind", "sections": [
            {"title": " Singles\u0007 ", "albums": [4, 9]}, {"title": "Albums", "albums": [2]}]}]}"#).unwrap();
        let [Action::ArrangeArtist { artist, sections }] = &r.actions[..] else { panic!("{r:?}") };
        let mut sections = sections.clone();
        assert_eq!((artist.as_str(), prepare_groups(&mut sections)), ("a:mara lind", Ok(())));
        assert_eq!(sections[0], AlbumGroup { title: "Singles".into(), albums: vec![4, 9] });
        assert!(prepare_groups(&mut [AlbumGroup { title: " ".into(), albums: vec![] }]).is_err());
        assert!(prepare_groups(&mut vec![AlbumGroup { title: "T".into(), albums: vec![] }; MAX_GROUPS + 1]).is_err());
        assert!(prepare_groups(&mut vec![AlbumGroup { title: "T".into(), albums: vec![1; MAX_ARRANGED / 2] }; 2]).is_ok());
        assert!(prepare_groups(&mut vec![AlbumGroup { title: "T".into(), albums: vec![1; MAX_ARRANGED / 2 + 1] }; 2]).is_err());
    }

    #[test]
    fn songs_are_added_to_the_queue_or_played_by_their_ids_a_few_at_a_time() {
        let r = Reply::parse(br#"{"actions": [{"type": "queue_add", "queue": 4, "remote_ids": ["a1", "b2", "a1"]}]}"#).unwrap();
        let [Action::QueueAdd { queue: 4, remote_ids }] = &r.actions[..] else { panic!("{r:?}") };
        let mut ids = remote_ids.clone();
        assert_eq!((prepare_remote_ids(&mut ids), ids), (Ok(()), vec!["a1".to_string(), "b2".into()]));
        assert!(prepare_remote_ids(&mut vec![]).is_err());
        assert!(prepare_remote_ids(&mut vec!["x".into(); MAX_QUEUE_ADD + 1]).is_err());
        assert!(prepare_remote_ids(&mut vec!["x".repeat(MAX_REMOTE_ID + 1)]).is_err());
        assert!(prepare_remote_ids(&mut vec!["a\nb".into()]).is_err() && prepare_remote_ids(&mut vec![String::new()]).is_err());
        let r = Reply::parse(br#"{"actions": [{"type": "queue_play", "remote_ids": ["a1"]}, {"type": "set_control", "id": "keep", "on": true}]}"#).unwrap();
        assert_eq!(r.actions, [Action::QueuePlay { remote_ids: vec!["a1".into()] }, Action::SetControl { id: "keep".into(), on: true }]);
        assert!(!crate::valid_key(QUEUE) && !crate::valid_key(PLAYER));
        let track = TrackInfo { title: "T".into(), artist: "A".into(), album: "B".into(), album_artist: "A".into(), duration: 1.0, library_id: 3, remote_id: Some("a1".into()) };
        let chosen = serde_json::to_string(&Event::MenuChosen { id: "radio".into(), track }).unwrap();
        assert!(chosen.starts_with(r#"{"type":"menu_chosen","id":"radio","track":{"title":"T""#) && chosen.contains(r#""remote_id":"a1""#), "{chosen}");
        let songs = Event::SongsChosen { id: "radio".into(), place: "album".into(), name: "B".into(), remote_id: Some("al1".into()), tracks: vec![] };
        assert_eq!(serde_json::to_string(&songs).unwrap(), r#"{"type":"songs_chosen","id":"radio","place":"album","name":"B","remote_id":"al1","tracks":[]}"#);
        let added = Event::QueueAdded { queue: 4, added: 1, missing: vec!["b2".into()] };
        assert_eq!(serde_json::to_string(&added).unwrap(), r#"{"type":"queue_added","queue":4,"added":1,"missing":["b2"]}"#);
        assert!(added.is_queue());
    }

    #[test]
    fn a_request_reads_as_a_plugin_writes_it() {
        let r = Reply::parse(br#"{"actions": [{"type": "http", "id": "a", "method": "POST", "url": "https://x.example/api",
            "headers": {"Accept": "application/json"}, "body": "{}", "timeout": 90}]}"#).unwrap();
        let [Action::Http(h)] = &r.actions[..] else { panic!("{r:?}") };
        assert_eq!((h.method, h.timeout, h.headers.len(), h.body.as_deref()), (HttpMethod::Post, Some(90), 1, Some("{}")));
    }
}

//! Where the user is and has been. Pure logic, unit-tested; `views` fills pages.

use library::ShelfQuery;
use library::query::SearchKind;

use crate::Page;

/// A place in the app. Content pages carry what they show, so going back to an album
/// shows that album again, not whichever one was opened last.
#[derive(Clone, Debug, PartialEq)]
pub enum Route {
    Page(Page),
    Album(i64),
    Artist(String),
    Playlist(i64),
    /// The smart playlist editor: for the smart playlist of that id, or -1 for a new one.
    /// Its draft is kept while elsewhere (playlists/smart.rs), so Back and Forward return to it.
    SmartEdit(i64),
    /// A home shelf in full: its query, its title, and for a random shelf the shuffle.
    /// Also a genre's or label's albums (from the Genres page). The title is the one the user
    /// gave (or the genre's name), as written; `None` for the query's own, translated when shown,
    /// so a change of language renames the open page.
    Shelf { query: ShelfQuery, title: Option<String>, seed: i64 },
    /// One section of a search in full ("See all").
    SearchAll { kind: SearchKind, query: String },
    /// Settings, showing one of its sections (`settings::nav::SECTIONS`). Changing the
    /// section replaces the entry rather than adding one: Back leaves Settings, and
    /// returns to the section that was left.
    Settings(usize),
    /// A plugin's page (plugins/pages.rs), with the title its manifest gives it.
    Plugin { plugin: String, page: String, title: String },
}

impl Default for Route {
    fn default() -> Self {
        Route::Page(Page::Home)
    }
}

impl Route {
    /// The page name shown in the navigation pill.
    pub fn title(&self) -> String {
        match self {
            Route::Shelf { title: Some(title), .. } => title.clone(),
            Route::Shelf { query, title: None, .. } => marquee_i18n::tr_str(&query.default_title()),
            Route::SearchAll { kind, query } => search_title(*kind, query),
            Route::SmartEdit(id) if *id < 0 => tr!("New smart playlist"),
            Route::SmartEdit(_) => tr!("Edit smart playlist"),
            Route::Plugin { title, .. } => title.clone(),
            other => marquee_i18n::tr_static(other.page_name()).into(),
        }
    }

    fn page_name(&self) -> &'static str {
        match self {
            Route::Album(_) => tr_noop!("Album"),
            Route::Artist(_) => tr_noop!("Artist"),
            Route::Playlist(_) => tr_noop!("Playlist"),
            Route::SmartEdit(_) => tr_noop!("Smart playlist"),
            Route::Shelf { .. } => tr_noop!("Shelf"),
            Route::SearchAll { .. } => tr_noop!("Search"),
            Route::Settings(_) => tr_noop!("Settings"),
            Route::Plugin { .. } => tr_noop!("Plugin"),
            Route::Page(p) => match p {
                Page::Home => tr_noop!("Home"),
                Page::Albums => tr_noop!("Albums"),
                Page::Album => tr_noop!("Album"),
                Page::Artist => tr_noop!("Artist"),
                Page::Search => tr_noop!("Search"),
                Page::Playlists => tr_noop!("Playlists"),
                Page::Playlist => tr_noop!("Playlist"),
                Page::NowPlaying => tr_noop!("Now playing"),
                Page::Settings => tr_noop!("Settings"),
                Page::Shelves => tr_noop!("Home shelves"),
                Page::Shelf => tr_noop!("Shelf"),
                Page::Artists => tr_noop!("Artists"),
                Page::Genres => tr_noop!("Genres"),
                Page::Labels => tr_noop!("Labels"),
                Page::Tracks => tr_noop!("Tracks"),
                Page::Smart => tr_noop!("Smart playlist"),
                Page::SmartEdit => tr_noop!("Smart playlist"),
                Page::Listening => tr_noop!("Listening"),
                Page::Radio => tr_noop!("Radio"),
                Page::Plugin => tr_noop!("Plugin"),
            },
        }
    }
}

/// A search section's full page title ("Albums for “night”"), on the page and in the pill.
pub fn search_title(kind: SearchKind, query: &str) -> String {
    match kind {
        SearchKind::Albums => tr!("Albums for “{}”", query.trim()),
        SearchKind::Artists => tr!("Artists for “{}”", query.trim()),
        SearchKind::Tracks => tr!("Tracks for “{}”", query.trim()),
    }
}

const LIMIT: usize = 100;

/// Browser-style history: a back stack, the current place, a forward stack. Each entry
/// remembers how far its page was scrolled when it was left, so Back returns there.
#[derive(Debug, Default)]
pub struct History {
    back: Vec<(Route, f32)>,
    pub current: Route,
    forward: Vec<(Route, f32)>,
}

impl History {
    /// Record that `to` is now shown, after `current`, which was scrolled to `scroll`.
    /// Clears forward.
    pub fn push(&mut self, to: Route, scroll: f32) {
        let from = std::mem::replace(&mut self.current, to);
        if from != self.current {
            self.back.push((from, scroll));
            if self.back.len() > LIMIT {
                self.back.remove(0);
            }
        }
        self.forward.clear();
    }

    /// The place to show for Back and its saved scroll; `current` (scrolled to `scroll`)
    /// moves to the forward stack. A place that no longer exists is skipped by stepping
    /// again.
    pub fn back(&mut self, scroll: f32) -> Option<(Route, f32)> {
        let (to, saved) = self.back.pop()?;
        let from = std::mem::replace(&mut self.current, to.clone());
        self.forward.push((from, scroll));
        Some((to, saved))
    }

    pub fn forward(&mut self, scroll: f32) -> Option<(Route, f32)> {
        let (to, saved) = self.forward.pop()?;
        let from = std::mem::replace(&mut self.current, to.clone());
        self.back.push((from, scroll));
        Some((to, saved))
    }

    /// Show `to` in place of the current place (no new history entry): a Settings
    /// section chosen on the page.
    pub fn replace(&mut self, to: Route) {
        self.current = to;
    }

    pub fn can_back(&self) -> bool {
        !self.back.is_empty()
    }

    pub fn can_forward(&self) -> bool {
        !self.forward.is_empty()
    }
}

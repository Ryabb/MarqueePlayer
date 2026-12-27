//! Release sections (README.md): an artist's own albums in sections by their release type, as
//! MusicBrainz names them (the RELEASETYPE tag Picard writes, or a music server's). Each kind
//! has a section of its own unless the user switched it off on the plugin's page in Settings;
//! what is left, and an album of no known type, stays under Albums. The albums the artist
//! appears on are left to the page's own Appears on.

use marquee_plugin::ui::{Body, Node, section, text};
use marquee_plugin::{Action, AlbumGroup, AlbumInfo, Event, Plugin, storage};

/// The kinds an album can be put under, in the page's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Album,
    Ep,
    Single,
    Live,
    Compilation,
    Soundtrack,
    Remix,
    Demo,
}

/// The kinds that can have a section of their own, in the page's order, each with the key its
/// switch has on the plugin's page of settings.
const OWN: [(Kind, &str); 7] = [(Kind::Ep, "ep"), (Kind::Single, "single"), (Kind::Live, "live"), (Kind::Compilation, "compilation"), (Kind::Soundtrack, "soundtrack"), (Kind::Remix, "remix"), (Kind::Demo, "demo")];

/// The order an album's types are looked at: a secondary type before the primary one, so that
/// a live EP is a live album, and a compilation a compilation whatever else it is.
const FIRST: [Kind; 7] = [Kind::Compilation, Kind::Soundtrack, Kind::Live, Kind::Remix, Kind::Demo, Kind::Ep, Kind::Single];

/// The page of settings (plugin.toml).
const PAGE: &str = "options";
/// The switch that puts singles and EPs in one section.
const TOGETHER: &str = "together";

/// Whether an album of `release_type` is of `kind`: its types split on anything but a letter
/// or a digit, so the app's "album; live" and ID3v2.3's "album/live" both read; only the first,
/// the primary, can make it a single or an EP.
fn is(release_type: &str, kind: Kind) -> bool {
    let t = release_type.to_ascii_lowercase();
    let words: Vec<&str> = t.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let any = |w: &str| words.contains(&w);
    match kind {
        Kind::Ep => words.first() == Some(&"ep"),
        Kind::Single => words.first() == Some(&"single"),
        Kind::Compilation => any("compilation"),
        Kind::Soundtrack => any("soundtrack"),
        Kind::Live => any("live"),
        Kind::Remix => any("remix"),
        Kind::Demo => any("demo"),
        Kind::Album => false,
    }
}

/// The section names, and the page of settings, in one language.
struct Words {
    albums: &'static str,
    eps: &'static str,
    singles: &'static str,
    singles_eps: &'static str,
    live: &'static str,
    compilations: &'static str,
    soundtracks: &'static str,
    remixes: &'static str,
    demos: &'static str,
    heading: &'static str,
    note: &'static str,
    together: &'static str,
    together_hint: &'static str,
}

const EN: Words = Words {
    albums: "Albums",
    eps: "EPs",
    singles: "Singles",
    singles_eps: "Singles and EPs",
    live: "Live albums",
    compilations: "Compilations",
    soundtracks: "Soundtracks",
    remixes: "Remixes",
    demos: "Demos",
    heading: "Sections on artist pages",
    note: "Each kind switched on has a section of its own; the rest stay under Albums.",
    together: "Singles and EPs together",
    together_hint: "One section for both.",
};

/// The app's languages but English, by tag. "Albums" is each catalog's own word for it, as the
/// page's own section has it.
const LANGUAGES: &[(&str, Words)] = &[
    ("de", Words { albums: "Alben", eps: "EPs", singles: "Singles", singles_eps: "Singles und EPs", live: "Live-Alben", compilations: "Compilations", soundtracks: "Soundtracks", remixes: "Remixe", demos: "Demos", heading: "Abschnitte auf Interpretenseiten", note: "Jede eingeschaltete Art bekommt einen eigenen Abschnitt; der Rest bleibt unter Alben.", together: "Singles und EPs zusammen", together_hint: "Ein Abschnitt für beide." }),
    ("es", Words { albums: "Álbumes", eps: "EP", singles: "Sencillos", singles_eps: "Sencillos y EP", live: "Álbumes en vivo", compilations: "Recopilatorios", soundtracks: "Bandas sonoras", remixes: "Remixes", demos: "Maquetas", heading: "Secciones en las páginas de artistas", note: "Cada tipo activado tiene su propia sección; el resto queda en Álbumes.", together: "Sencillos y EP juntos", together_hint: "Una sola sección para ambos." }),
    ("es-ES", Words { albums: "Álbumes", eps: "EP", singles: "Sencillos", singles_eps: "Sencillos y EP", live: "Álbumes en directo", compilations: "Recopilatorios", soundtracks: "Bandas sonoras", remixes: "Remezclas", demos: "Maquetas", heading: "Secciones en las páginas de artistas", note: "Cada tipo activado tiene su propia sección; el resto queda en Álbumes.", together: "Sencillos y EP juntos", together_hint: "Una sola sección para ambos." }),
    ("fr", Words { albums: "Albums", eps: "EP", singles: "Singles", singles_eps: "Singles et EP", live: "Albums live", compilations: "Compilations", soundtracks: "Bandes originales", remixes: "Remix", demos: "Démos", heading: "Sections des pages d’artiste", note: "Chaque type activé a sa propre section ; le reste demeure sous Albums.", together: "Singles et EP ensemble", together_hint: "Une seule section pour les deux." }),
    ("it", Words { albums: "Album", eps: "EP", singles: "Singoli", singles_eps: "Singoli ed EP", live: "Album live", compilations: "Compilation", soundtracks: "Colonne sonore", remixes: "Remix", demos: "Demo", heading: "Sezioni nelle pagine degli artisti", note: "Ogni tipo attivato ha una sezione tutta sua; il resto resta in Album.", together: "Singoli ed EP insieme", together_hint: "Una sola sezione per entrambi." }),
    ("ja", Words { albums: "アルバム", eps: "EP", singles: "シングル", singles_eps: "シングル・EP", live: "ライブアルバム", compilations: "コンピレーション", soundtracks: "サウンドトラック", remixes: "リミックス", demos: "デモ", heading: "アーティストページのセクション", note: "オンにした種類はそれぞれ専用のセクションに分かれ、残りは「アルバム」に入ります。", together: "シングルとEPをまとめる", together_hint: "両方を1つのセクションにします。" }),
    ("ko", Words { albums: "앨범", eps: "EP", singles: "싱글", singles_eps: "싱글 및 EP", live: "라이브 앨범", compilations: "컴필레이션", soundtracks: "사운드트랙", remixes: "리믹스", demos: "데모", heading: "아티스트 페이지의 섹션", note: "켠 종류마다 섹션이 따로 생기고, 나머지는 앨범에 남습니다.", together: "싱글과 EP 함께", together_hint: "둘을 한 섹션에 넣습니다." }),
    ("nl", Words { albums: "Albums", eps: "Ep's", singles: "Singles", singles_eps: "Singles en ep's", live: "Livealbums", compilations: "Verzamelalbums", soundtracks: "Soundtracks", remixes: "Remixen", demos: "Demo's", heading: "Secties op artiestpagina's", note: "Elke soort die aan staat krijgt een eigen sectie; de rest blijft onder Albums.", together: "Singles en ep's samen", together_hint: "Eén sectie voor beide." }),
    ("pl", Words { albums: "Albumy", eps: "EP", singles: "Single", singles_eps: "Single i EP", live: "Albumy koncertowe", compilations: "Składanki", soundtracks: "Ścieżki dźwiękowe", remixes: "Remiksy", demos: "Dema", heading: "Sekcje na stronach wykonawców", note: "Każdy włączony rodzaj ma własną sekcję; reszta zostaje w sekcji Albumy.", together: "Single i EP razem", together_hint: "Jedna sekcja dla obu." }),
    ("pt-BR", Words { albums: "Álbuns", eps: "EPs", singles: "Singles", singles_eps: "Singles e EPs", live: "Álbuns ao vivo", compilations: "Coletâneas", soundtracks: "Trilhas sonoras", remixes: "Remixes", demos: "Demos", heading: "Seções nas páginas de artistas", note: "Cada tipo ativado tem uma seção própria; o resto fica em Álbuns.", together: "Singles e EPs juntos", together_hint: "Uma seção só para os dois." }),
    ("ru", Words { albums: "Альбомы", eps: "EP", singles: "Синглы", singles_eps: "Синглы и EP", live: "Концертные альбомы", compilations: "Сборники", soundtracks: "Саундтреки", remixes: "Ремиксы", demos: "Демо", heading: "Разделы на страницах исполнителей", note: "Каждый включённый вид получает свой раздел; остальное остаётся в разделе «Альбомы».", together: "Синглы и EP вместе", together_hint: "Один раздел для обоих." }),
    ("zh-Hans", Words { albums: "专辑", eps: "EP", singles: "单曲", singles_eps: "单曲和 EP", live: "现场专辑", compilations: "合辑", soundtracks: "原声带", remixes: "混音", demos: "小样", heading: "艺人页面的分区", note: "开启的每种类型各有自己的分区，其余留在“专辑”中。", together: "单曲和 EP 合并", together_hint: "两者放在同一个分区。" }),
    ("zh-Hant", Words { albums: "專輯", eps: "EP", singles: "單曲", singles_eps: "單曲與 EP", live: "現場專輯", compilations: "合輯", soundtracks: "原聲帶", remixes: "混音", demos: "試聽帶", heading: "藝人頁面的分區", note: "開啟的每種類型各有自己的分區，其餘留在「專輯」中。", together: "單曲與 EP 合併", together_hint: "兩者放在同一個分區。" }),
];

/// The words for `language` (`language_changed`): by its tag, then by its first part
/// (`es-MX` takes `es`, `zh-Hant-TW` `zh-Hant`), and English for any other.
fn words(language: &str) -> &'static Words {
    let find = |tag: &str| LANGUAGES.iter().find(|(t, _)| t.eq_ignore_ascii_case(tag)).map(|(_, w)| w);
    let mut tag = language;
    loop {
        if let Some(w) = find(tag) {
            return w;
        }
        match tag.rfind('-') {
            Some(i) => tag = &tag[..i],
            None => return &EN,
        }
    }
}

impl Words {
    fn title(&self, kind: Kind, together: bool) -> &'static str {
        match kind {
            Kind::Album => self.albums,
            Kind::Ep | Kind::Single if together => self.singles_eps,
            Kind::Ep => self.eps,
            Kind::Single => self.singles,
            Kind::Live => self.live,
            Kind::Compilation => self.compilations,
            Kind::Soundtrack => self.soundtracks,
            Kind::Remix => self.remixes,
            Kind::Demo => self.demos,
        }
    }
}

#[derive(Default)]
struct Sections {
    language: String,
    /// The kinds switched off on its page of settings, by key (storage, `off`).
    off: Vec<String>,
    /// Singles and EPs in one section (storage, `together`).
    together: bool,
    /// The artist page last opened: its key and albums, arranged again when a setting changes.
    last: Option<(String, Vec<AlbumInfo>)>,
}

impl Sections {
    fn on(&self, key: &str) -> bool {
        !self.off.iter().any(|k| k == key)
    }

    /// An album's section: the first of its kinds switched on, else Albums. Singles and EPs
    /// together are one kind.
    fn kind(&self, release_type: Option<&str>) -> Kind {
        let t = release_type.unwrap_or_default();
        let kind = FIRST.iter().copied().find(|&k| self.on(key(k)) && is(t, k)).unwrap_or(Kind::Album);
        if self.together && kind == Kind::Single { Kind::Ep } else { kind }
    }

    /// The artist's own albums in their sections, in the page's order, empty ones left out.
    fn arrange(&self, artist: &str, albums: &[AlbumInfo]) -> Action {
        let w = words(&self.language);
        let order = std::iter::once(Kind::Album).chain(OWN.iter().map(|(k, _)| *k));
        let sections = order
            .map(|k| AlbumGroup { title: w.title(k, self.together).into(), albums: albums.iter().filter(|a| !a.appears && self.kind(a.release_type.as_deref()) == k).map(|a| a.id).collect() })
            .filter(|g| !g.albums.is_empty())
            .collect();
        Action::ArrangeArtist { artist: artist.into(), sections }
    }

    /// The page of settings as it is now: a switch for each kind, then one for singles and
    /// EPs together.
    fn page(&self) -> Action {
        let w = words(&self.language);
        let switch = |id: &str, label: &str, hint: &str, on: bool| Node { id: Some(id.into()), body: Body::Switch { label: label.into(), hint: hint.into(), on } };
        let mut children = vec![text(w.note)];
        children.extend(OWN.iter().map(|(k, key)| switch(key, w.title(*k, false), "", self.on(key))));
        children.push(switch(TOGETHER, w.together, w.together_hint, self.together));
        marquee_plugin::show_page(PAGE, vec![section(w.heading, children)])
    }

    /// What a setting changed: its page shown again, and the artist page last opened arranged
    /// again (it is drawn if it is on screen).
    fn changed(&self) -> Vec<Action> {
        let mut out = vec![self.page()];
        out.extend(self.last.as_ref().map(|(artist, albums)| self.arrange(artist, albums)));
        out
    }

    fn keep(&self) {
        if storage::set("off", &self.off.join(",")).is_err() || storage::set(TOGETHER, if self.together { "1" } else { "" }).is_err() {
            marquee_plugin::warn("the settings were not kept");
        }
    }
}

fn key(kind: Kind) -> &'static str {
    OWN.iter().find(|(k, _)| *k == kind).map_or("album", |(_, key)| key)
}

impl Plugin for Sections {
    fn event(&mut self, event: Event) -> Vec<Action> {
        match event {
            Event::Started { .. } => {
                self.off = storage::get("off").unwrap_or_default().split(',').filter(|k| !k.is_empty()).map(String::from).collect();
                self.together = storage::get(TOGETHER).is_some_and(|v| v == "1");
                vec![]
            }
            Event::LanguageChanged { language } => {
                self.language = language;
                self.changed()
            }
            Event::ArtistOpened { artist, albums, .. } => {
                let arranged = self.arrange(&artist, &albums);
                self.last = Some((artist, albums));
                vec![arranged]
            }
            Event::PageOpened { page } if page == PAGE => vec![self.page()],
            Event::Toggled { page, id, on } if page == PAGE => {
                if id == TOGETHER {
                    self.together = on;
                } else if OWN.iter().any(|(_, k)| *k == id) {
                    self.off.retain(|k| *k != id);
                    if !on {
                        self.off.push(id);
                    }
                } else {
                    return vec![];
                }
                self.keep();
                self.changed()
            }
            _ => vec![],
        }
    }
}

marquee_plugin::export!(Sections);

#[cfg(test)]
mod tests {
    use super::*;

    fn album(id: i64, release_type: Option<&str>, appears: bool) -> AlbumInfo {
        AlbumInfo { id, title: format!("A{id}"), year: None, release_type: release_type.map(String::from), appears }
    }

    fn opened(albums: Vec<AlbumInfo>) -> Event {
        Event::ArtistOpened { artist: "a:x".into(), name: "X".into(), albums }
    }

    fn sections(actions: &[Action]) -> Vec<(String, Vec<i64>)> {
        let Some(Action::ArrangeArtist { sections, .. }) = actions.iter().find(|a| matches!(a, Action::ArrangeArtist { .. })) else { panic!("{actions:?}") };
        sections.iter().map(|g| (g.title.clone(), g.albums.clone())).collect()
    }

    fn started() -> Sections {
        let mut s = Sections::default();
        s.event(Event::Started { api: 1 });
        s
    }

    #[test]
    fn an_album_goes_under_the_first_of_its_kinds() {
        let s = Sections::default();
        assert_eq!(s.kind(None), Kind::Album);
        assert_eq!(s.kind(Some("album")), Kind::Album);
        assert_eq!(s.kind(Some("other")), Kind::Album, "any other type is an album");
        assert_eq!(s.kind(Some("single")), Kind::Single);
        assert_eq!(s.kind(Some("EP")), Kind::Ep);
        assert_eq!(s.kind(Some("album; live")), Kind::Live);
        assert_eq!(s.kind(Some("ep/live")), Kind::Live, "ID3v2.3, and a secondary type first");
        assert_eq!(s.kind(Some("album; compilation; live")), Kind::Compilation);
        assert_eq!(s.kind(Some("album; soundtrack")), Kind::Soundtrack);
        assert_eq!(s.kind(Some("single; remix")), Kind::Remix);
        assert_eq!(s.kind(Some("album; demo")), Kind::Demo);
        assert_eq!(s.kind(Some("album; single")), Kind::Album, "only the primary type is a single");
        assert_eq!(s.kind(Some("live")), Kind::Live, "a type MusicBrainz has only as secondary, written alone");
    }

    #[test]
    fn its_own_albums_are_arranged_in_the_pages_order_and_those_it_appears_on_left_alone() {
        let mut s = started();
        let got = s.event(opened(vec![album(1, Some("album"), false), album(2, Some("single"), false), album(3, None, false), album(4, Some("ep"), false), album(5, Some("album; live"), false), album(6, Some("single"), true)]));
        assert_eq!(sections(&got), [("Albums".into(), vec![1, 3]), ("EPs".into(), vec![4]), ("Singles".into(), vec![2]), ("Live albums".into(), vec![5])]);
        assert!(matches!(&got[0], Action::ArrangeArtist { artist, .. } if artist == "a:x"));
        assert!(s.event(Event::Started { api: 1 }).is_empty());
        let none = s.event(opened(vec![album(7, Some("single"), true)]));
        assert!(sections(&none).is_empty(), "an artist with no albums of their own: no sections, so the page's own show");
    }

    #[test]
    fn a_kind_switched_off_stays_under_albums_and_the_setting_is_kept() {
        let mut s = started();
        s.event(opened(vec![album(1, Some("album; live"), false), album(2, Some("ep; live"), false), album(3, Some("single"), false), album(4, Some("ep"), false)]));
        let got = s.event(Event::Toggled { page: PAGE.into(), id: "live".into(), on: false });
        assert!(matches!(&got[0], Action::ShowPage { page, .. } if page == PAGE), "its page shown again");
        assert_eq!(sections(&got), [("Albums".into(), vec![1]), ("EPs".into(), vec![2, 4]), ("Singles".into(), vec![3])], "the artist last opened arranged again");
        let got = s.event(Event::Toggled { page: PAGE.into(), id: TOGETHER.into(), on: true });
        assert_eq!(sections(&got), [("Albums".into(), vec![1]), ("Singles and EPs".into(), vec![2, 3, 4])]);
        let again = started();
        assert_eq!((again.off.clone(), again.together), (vec!["live".to_string()], true), "kept for the next run");
        assert!(s.event(Event::Toggled { page: "other".into(), id: "live".into(), on: true }).is_empty());
    }

    #[test]
    fn titles_follow_the_language() {
        let mut s = started();
        s.event(Event::LanguageChanged { language: "fr".into() });
        let got = s.event(opened(vec![album(1, None, false), album(2, Some("album; live"), false)]));
        assert_eq!(sections(&got), [("Albums".into(), vec![1]), ("Albums live".into(), vec![2])]);
        let got = s.event(Event::LanguageChanged { language: "zh-Hant-TW".into() });
        assert_eq!(sections(&got)[1].0, "現場專輯", "the artist last opened arranged again in it");
        s.event(Event::LanguageChanged { language: "en-GB".into() });
        assert_eq!(words("sv").albums, "Albums", "English for any other");
        assert_eq!(words("es-MX").live, "Álbumes en vivo");
        let Some(Action::ShowPage { children, .. }) = s.event(Event::PageOpened { page: PAGE.into() }).pop() else { panic!() };
        let Body::Section { title, children, .. } = &children[0].body else { panic!() };
        assert_eq!((title.as_str(), children.len()), ("Sections on artist pages", 1 + OWN.len() + 1));
    }

    #[test]
    fn every_language_has_all_its_words() {
        for (tag, w) in LANGUAGES {
            let all = [w.albums, w.eps, w.singles, w.singles_eps, w.live, w.compilations, w.soundtracks, w.remixes, w.demos, w.heading, w.note, w.together, w.together_hint];
            assert!(all.iter().all(|s| !s.trim().is_empty() && s.chars().count() <= 120), "{tag}");
        }
    }
}

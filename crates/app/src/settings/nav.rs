//! Settings' sections and its "Find a setting" box. The page shows one section at a time
//! (`SettingsView.section`); which one is part of the Settings history entry
//! (`nav::Route::Settings`), so Back leaves Settings and returns to the section it left,
//! and opening Settings again shows the section last shown. The filter finds a setting by
//! its name or what it is about, across sections, and goes to it. Pure and unit-tested;
//! `views` shows the results.

use library::fold::fold;
use slint::ComponentHandle;

use crate::keys::map::Action;

/// The sections, in the order the page lists them (pages/settings/settings.slint, `SettingsLayout`).
pub const SECTIONS: [&str; 9] = [
    tr_noop!("Library"),
    tr_noop!("Playback"),
    tr_noop!("Equalizer"),
    tr_noop!("Now playing"),
    tr_noop!("Interface"),
    tr_noop!("System"),
    tr_noop!("Connections"),
    tr_noop!("Keys"),
    tr_noop!("About"),
];

/// The music folders, the server and what is streamed from it, tag editing.
pub const LIBRARY: usize = 0;
/// The output device, crossfade and volume levelling (once Output and Playback).
pub const PLAYBACK: usize = 1;
pub const EQUALIZER: usize = 2;
/// The Lyrics tab's lookup and the visualizer (once Lyrics and Visualizer).
pub const NOW_PLAYING: usize = 3;
/// The interface's size, what it shows, the home shelves and the sidebar (once part of
/// Window, and Home).
pub const INTERFACE: usize = 4;
/// Closing the window, the tray, starting with the session, file types (once part of Window).
pub const SYSTEM: usize = 5;
pub const CONNECTIONS: usize = 6;
pub const KEYS: usize = 7;
pub const ABOUT: usize = 8;

/// Every setting the filter knows: its name as the page shows it (a row's label, so the
/// row can be outlined when the filter goes to it), its section, and other words someone
/// might look for it by.
const SETTINGS: &[(&str, usize, &str)] = &[
    (tr_noop!("Add folder"), LIBRARY, "music folders library directory location path remove folder"),
    (tr_noop!("Rescan"), LIBRARY, "scan scanning refresh update library status progress unreadable files skipped broken"),
    (tr_noop!("Remove missing tracks"), LIBRARY, "held back missing deleted guard prune clean"),
    (tr_noop!("Server"), LIBRARY, "plex token navidrome subsonic opensubsonic server remote network nas home sign in sign out log in connect address url user password account sync catalog streaming"),
    (tr_noop!("Music library"), LIBRARY, "plex server library section music choose select use library sync"),
    (tr_noop!("Sync favourites with the server"), LIBRARY, "plex navidrome subsonic server five-star rating favourite favorite heart hearts star starred two-way both ways write back"),
    (tr_noop!("Report plays to the server"), LIBRARY, "plex navidrome subsonic server plays play count counts history dashboard timeline now playing scrobble scrobbling"),
    (tr_noop!("Scrobble server tracks from this app"), LIBRARY, "plex navidrome subsonic server last.fm lastfm last fm listenbrainz listen brainz listens scrobbling twice double duplicate"),
    (tr_noop!("Allow tag editing"), LIBRARY, "edit tags tag editing editor write change modify fix metadata title artist album cover art picture retag tagger"),
    (tr_noop!("Undo history"), LIBRARY, "tag editing undo revert journal edits saves clear disk space size"),
    (tr_noop!("Volume levelling"), PLAYBACK, "replaygain replay gain volume levelling leveling loudness normalize normalise gain track album r128 lufs"),
    (tr_noop!("Levelling preamp"), PLAYBACK, "preamp gain db decibel louder quieter replaygain volume levelling"),
    (tr_noop!("Clipping protection"), PLAYBACK, "peak clip clipping distortion replaygain"),
    (tr_noop!("Limit loud peaks"), PLAYBACK, "limiter crackle distortion clipping loud mastering"),
    (tr_noop!("Crossfade"), PLAYBACK, "cross fade fading blend mix overlap transition dj between tracks gap gapless"),
    (tr_noop!("Crossfade length"), PLAYBACK, "cross fade seconds duration overlap how long"),
    (tr_noop!("Keep albums gapless"), PLAYBACK, "gapless album live mix continuous cross fade"),
    (tr_noop!("Crossfade when skipping"), PLAYBACK, "skip next previous manual cross fade"),
    (tr_noop!("Streaming quality"), LIBRARY, "playback plex navidrome subsonic server music bitrate kbps mp3 bandwidth remote mobile data hotspot"),
    (tr_noop!("Download folder"), LIBRARY, "playback plex navidrome subsonic server music from the server downloads downloaded albums offline location directory path"),
    (tr_noop!("Streaming cache"), LIBRARY, "playback plex navidrome subsonic server music from the server streaming stream cache keep downloads downloaded tracks offline disk space size limit cap"),
    (tr_noop!("Cached tracks"), LIBRARY, "playback plex navidrome subsonic server music from the server streaming stream cache downloads downloaded clear delete free disk space size"),
    (tr_noop!("Equalizer"), EQUALIZER, "eq equaliser equalization equalisation sound tone bass treble presets graphic parametric sliders bands autoeq headphones correction"),
    (tr_noop!("Equalizer preamp"), EQUALIZER, "eq equaliser headroom clipping gain auto"),
    (tr_noop!("Separate setting for this device"), EQUALIZER, "eq equaliser headphones speakers per device output device own preset"),
    (tr_noop!("Copy equalizer settings"), EQUALIZER, "eq equaliser clipboard copy share send export equalizer apo autoeq peace graphiceq wavelet easyeffects text"),
    (tr_noop!("Paste equalizer settings"), EQUALIZER, "eq equaliser clipboard paste import equalizer apo autoeq parametriceq fixedbandeq graphiceq wavelet room eq wizard rew easyeffects pulseeffects peace headphone correction preset file"),
    (tr_noop!("Output device"), PLAYBACK, "output speakers headphones dac sound card audio device default wasapi"),
    (tr_noop!("Exclusive mode"), PLAYBACK, "output exclusive bit-perfect bitperfect wasapi sample rate mixer audiophile"),
    (tr_noop!("Look up lyrics online"), NOW_PLAYING, "lyrics lrclib internet network online privacy lyrics synced now playing"),
    (tr_noop!("Visualizer"), NOW_PLAYING, "spectrum bars now playing frequency animation analyser analyzer on off"),
    (tr_noop!("Presets"), NOW_PLAYING, "visualizer look preset classic prism skyline calm bonfire halo saturn eclipse reset"),
    (tr_noop!("Your presets"), NOW_PLAYING, "visualizer look preset save mine own rename update delete share send copy paste clipboard chat export import file mpviz"),
    (tr_noop!("Style"), NOW_PLAYING, "visualizer bars line ring radial circle halo cover jacket ripples sparks embers bonfire fire saturn dust orbit eclipse flare variant kind"),
    (tr_noop!("Where it shows"), NOW_PLAYING, "visualizer where placement behind panel tab full page fullscreen full screen position mode shift+v"),
    (tr_noop!("Colours"), NOW_PLAYING, "visualizer colors colours gradient palette accent cover rainbow prism classic custom"),
    (tr_noop!("Custom colours"), NOW_PLAYING, "visualizer custom colors colours gradient foot middle top own pick"),
    (tr_noop!("Colour by"), NOW_PLAYING, "visualizer color by colour by height frequency gradient across up"),
    (tr_noop!("Reflection"), NOW_PLAYING, "visualizer mirror reflection reflex"),
    (tr_noop!("Reflection height"), NOW_PLAYING, "visualizer reflection reflex size tall short"),
    (tr_noop!("Reflection strength"), NOW_PLAYING, "visualizer reflection reflex bright brightness faint strong"),
    (tr_noop!("Mirror"), NOW_PLAYING, "visualizer symmetric symmetrical middle centre center both sides"),
    (tr_noop!("Detail"), NOW_PLAYING, "visualizer bars resolution width count fine coarse"),
    (tr_noop!("Peak caps"), NOW_PLAYING, "visualizer peaks caps hold"),
    (tr_noop!("Speed"), NOW_PLAYING, "visualizer motion smoothing smooth snappy fast slow decay"),
    (tr_noop!("Sensitivity"), NOW_PLAYING, "visualizer gain level db range height loud quiet"),
    (tr_noop!("Around the cover"), NOW_PLAYING, "visualizer ring kind variant ripples saturn eclipse halo circle"),
    (tr_noop!("Pulse the cover"), NOW_PLAYING, "visualizer ring cover jacket artwork zoom pulse beat kick bounce"),
    (tr_noop!("Intensity"), NOW_PLAYING, "visualizer ring halo swing peaks motion movement bigger smaller ripples"),
    (tr_noop!("Opacity"), NOW_PLAYING, "visualizer prominence opacity faint strong strength transparency transparent see-through dim behind the page"),
    (tr_noop!("Frame rate"), NOW_PLAYING, "visualizer fps frames 30 60 auto automatic battery laptop cpu low power mode"),
    (tr_noop!("Reset the visualizer"), NOW_PLAYING, "visualizer defaults default reset restore classic presets start over"),
    (tr_noop!("Bundled themes"), INTERFACE, "appearance colour color palette theme switch select dark light restore default reset"),
    (tr_noop!("Your themes"), INTERFACE, "appearance colour color palette open themes folder install add custom file toml"),
    (tr_noop!("Use album artwork colours"), INTERFACE, "appearance theme accent color colour fixed album art cover dynamic follow"),
    (tr_noop!("Home shelves"), INTERFACE, "home page shelves edit order hide recently added random explore favourites"),
    (tr_noop!("Sidebar"), INTERFACE, "home sidebar navigation menu left entries items pages links show hide remove albums artists genres labels search playlists now playing radio"),
    (tr_noop!("Your playlists"), INTERFACE, "home sidebar playlists list under the entries show hide drop drag"),
    (tr_noop!("Your stations"), INTERFACE, "home sidebar radio stations internet radio streams list under the playlists show hide"),
    (tr_noop!("Interface size"), INTERFACE, "window zoom zoom in zoom out scale scaling bigger smaller larger text size font size magnify ui dpi display pinch ctrl plus minus 100% accessibility"),
    (tr_noop!("Language"), INTERFACE, "language locale translation english french german spanish italian portuguese dutch polish russian japanese korean chinese"),
    (tr_noop!("Closing the window"), SYSTEM, "window close button hide to tray keep playing quit exit minimize close window background"),
    (tr_noop!("Clicking the tray icon"), SYSTEM, "window click on the tray icon tray notification area taskbar icon click double click play pause show hide window middle wheel scroll volume next"),
    // Its name is the platform's (`find_in`'s `named`).
    (tr_noop!("Start with Windows"), SYSTEM, "window startup autostart auto start login sign in boot launch tray minimized"),
    (tr_noop!("Default app for music files"), SYSTEM, "window default apps associations file types open with mp3 flac register choose"),
    (tr_noop!("Animated tray icon"), SYSTEM, "window tray notification area taskbar icon animation moving bars"),
    (tr_noop!("Hide the player bar while playing"), INTERFACE, "window auto-hide autohide auto hide player bar controls bottom slide away"),
    (tr_noop!("Show technical details"), INTERFACE, "window format codec bitrate kbps sample rate khz bit depth 24-bit hi-res lossless flac mp3 channels quality audio properties info"),
    (tr_noop!("Middle-click scrolling"), INTERFACE, "window autoscroll auto scroll middle mouse button wheel click pan browser"),
    (tr_noop!("Last.fm"), CONNECTIONS, "scrobble scrobbling account api key secret connect disconnect lastfm last fm services accounts"),
    (tr_noop!("ListenBrainz"), CONNECTIONS, "listenbrainz listen brainz musicbrainz metabrainz listens scrobble scrobbling history account user token connect disconnect services accounts"),
    (tr_noop!("ListenBrainz server address"), CONNECTIONS, "listenbrainz self-hosted self hosted own server compatible maloja api url address http"),
    (tr_noop!("Love favourites on ListenBrainz"), CONNECTIONS, "listenbrainz love loved like liked feedback favourite favorite heart hearts musicbrainz recording"),
    (tr_noop!("Show on Discord"), CONNECTIONS, "discord rich presence rpc status activity listening to profile now playing services accounts"),
    (tr_noop!("Application ID"), CONNECTIONS, "discord rich presence rpc client id app developer portal own name custom"),
    (tr_noop!("Installed plugins"), CONNECTIONS, "plugins plugin extensions extension add-ons addons wasm webassembly install allow permissions"),
    (tr_noop!("Check for plugin updates"), CONNECTIONS, "plugins plugin update updates upgrade new version latest release download github automatic daily signed signature"),
    (tr_noop!("Reset all keys"), KEYS, "shortcuts hotkeys keyboard remap bindings defaults"),
    (tr_noop!("Version"), ABOUT, "about version number build release copy bug report system windows renderer edition portable installed copyright"),
    (tr_noop!("Check for updates"), ABOUT, "update updates upgrade new version latest release download github check"),
    (tr_noop!("Check for updates automatically"), ABOUT, "update updates automatic daily new version notify notification github privacy internet network online"),
    (tr_noop!("Report a problem"), ABOUT, "diagnostics copy diagnostics crash crashed closed problem bug report support help log send error"),
    (tr_noop!("Settings"), ABOUT, "where files data folder location appdata settings.json config configuration open folder"),
    (tr_noop!("Theme"), ABOUT, "where files theme.toml colours colors accent glass blur motion look appdata"),
    (tr_noop!("Library database"), ABOUT, "where files data folder location appdata library.db sqlite schema backup plays favourites playlists disk space size"),
    (tr_noop!("Art cache"), ABOUT, "where files cache covers artwork images thumbnails localappdata disk space size delete"),
    (tr_noop!("Lyrics cache"), ABOUT, "where files cache lrclib localappdata disk space size delete"),
    (tr_noop!("Log"), ABOUT, "where files marquee-player.log logging diagnostics problem bug report"),
    (tr_noop!("Albums"), ABOUT, "library statistics stats count tracks total length duration hours size how many"),
    (tr_noop!("Tracks"), ABOUT, "library statistics stats count songs files number total"),
    (tr_noop!("Length"), ABOUT, "library statistics stats total duration hours days playing time"),
    (tr_noop!("Built with"), ABOUT, "acknowledgements credits open source licences licenses third-party slint symphonia opus sqlite skia"),
];

/// Settings shown only in some editions or on some systems (`platform::integration`).
fn offered(label: &str) -> bool {
    let edition = crate::edition::get();
    match label {
        "Start with Windows" => crate::platform::integration::autostart(edition).is_some(),
        "Default app for music files" => crate::platform::integration::default_apps_available(edition),
        "Animated tray icon" => crate::platform::system::TRAY_ANIMATES,
        "Clicking the tray icon" => crate::platform::system::TRAY_CLICK_CHOOSES,
        "Exclusive mode" => crate::platform::system::EXCLUSIVE_OFFERED,
        // Library > Server > Music library: Plex's libraries, once signed in to Plex.
        "Music library" => crate::state::with(|st| {
            st.app.upgrade().is_some_and(|app| {
                let s = app.global::<crate::Server>();
                s.get_plex() && s.get_signed_in()
            })
        })
        .unwrap_or(false),
        // Settings > Library > Music from the server, shown once there is a server or a cache.
        "Streaming quality" | "Download folder" | "Streaming cache" | "Cached tracks" => crate::server::streaming::settings_shown(),
        _ => true,
    }
}

/// A setting found: its name, its section.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub label: String,
    pub section: usize,
}

/// The settings `query` finds: each of its words somewhere in a setting's name, section
/// or other words (case, accents and width ignored). Settings whose name matches come
/// first, then the rest; the keys' actions (Keys) are found by what they do.
pub fn find(query: &str) -> Vec<Hit> {
    find_in(query, offered)
}

/// `find` among the settings `offered` says are shown.
fn find_in(query: &str, offered: impl Fn(&str) -> bool) -> Vec<Hit> {
    find_with_words(query, offered, &crate::platform::system::words())
}

/// `find_in` with explicit `platform_words` (already translated once by the platform module).
fn find_with_words(query: &str, offered: impl Fn(&str) -> bool, platform_words: &crate::platform::Words) -> Vec<Hit> {
    let words: Vec<String> = fold(query).split_whitespace().map(str::to_owned).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let actions = Action::ALL.iter().map(|a| (a.describe(), KEYS, "key shortcut"));
    // Found by the name the page shows (the language in use) and by the source's, which the
    // other words are in too; the hit is the shown name, as the page's row is labelled.
    // The exclusive setting's name is the platform's ("Bit-perfect playback" on Linux), and so
    // is starting with the system's ("Start with Windows", "Open at login" on macOS).
    let all: Vec<(&str, usize, &str)> = SETTINGS.iter().copied().filter(|(label, ..)| offered(label)).chain(actions).collect();
    let mut by_name = Vec::new();
    let mut by_other = Vec::new();
    for (label, section, other) in all {
        let (source, shown) = match label {
            "Exclusive mode" => (crate::platform::system::WORDS.exclusive_title, platform_words.exclusive_title),
            "Start with Windows" => (crate::platform::system::WORDS.autostart, platform_words.autostart),
            _ => (label, marquee_i18n::tr_static(label)),
        };
        let name = if shown == source { fold(source) } else { format!("{} {}", fold(shown), fold(source)) };
        let mut hay = format!("{} {} {} {}", name, fold(marquee_i18n::tr_static(SECTIONS[section])), fold(SECTIONS[section]), fold(other));
        // A palette can also be found by the translated heading or its row's button.
        let aliases: &[&str] = match label {
            "Bundled themes" => &[tr_noop!("Appearance"), tr_noop!("Restore default theme")],
            "Your themes" => &[tr_noop!("Open themes folder")],
            "Installed plugins" => &[tr_noop!("Open plugins folder")],
            _ => &[],
        };
        for &alias in aliases {
            hay.push(' ');
            hay.push_str(&fold(marquee_i18n::tr_static(alias)));
        }
        if !words.iter().all(|w| hay.contains(w.as_str())) {
            continue;
        }
        let hit = Hit { label: shown.to_owned(), section };
        if words.iter().all(|w| name.contains(w.as_str())) {
            by_name.push(hit);
        } else {
            by_other.push(hit);
        }
    }
    by_name.extend(by_other);
    by_name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_search_goes_to_the_picker_before_the_file_in_about() {
        for (query, label) in [
            ("theme", "Bundled themes"),
            ("appearance", "Bundled themes"),
            ("restore default theme", "Bundled themes"),
            ("open themes folder", "Your themes"),
            ("fixed accent", "Use album artwork colours"),
        ] {
            let hits = find_in(query, |_| true);
            assert_eq!(hits.first(), Some(&Hit { label: label.to_owned(), section: INTERFACE }), "{query}");
        }
        assert!(find_in("theme.toml", |_| true).iter().any(|h| h.section == ABOUT));
    }
}

//! Settings > Interface > Language: the language the app shows, System's (the closest of the
//! system's preferred languages, `marquee_i18n::system_choice`) unless one is chosen.
//!
//! The UI markup's text is Slint's (`@tr`, the catalogs bundled into the exe); what Rust writes
//! is `tr!`'s (crates/i18n), from the same catalogs. A change applies at once: both are told,
//! Slint redraws its own text, and what Rust wrote is written again (`refresh`).

use std::rc::Rc;

use marquee_i18n::{self as i18n, Language};
use slint::ComponentHandle;

use crate::menus::{Act, Entry};
use crate::state::State;
use crate::{AppWindow, Chrome};

/// The system's preferred languages, most preferred first (BCP 47: "fr-CA", "zh-Hans-CN").
fn system_languages() -> Vec<String> {
    sys_locale::get_locales().collect()
}

/// The language for a setting: the one it names, else System's.
pub fn resolve(setting: &str) -> &'static Language {
    match i18n::by_code(setting) {
        Some(l) if !setting.is_empty() => l,
        _ => i18n::system_choice(&system_languages()),
    }
}

/// At start, before anything is written: `tr!` in the setting's language (messages from
/// before the window, as a database that cannot be opened, are in it too).
pub fn init(setting: &str) {
    let l = resolve(setting);
    i18n::set(l);
    log::info!("language {} ({}; system {:?})", l.code, if setting.is_empty() { "System" } else { "chosen" }, system_languages());
}

/// The window's text in the language in use (once the window exists: Slint selects a bundled
/// language only then), Han characters in its fonts (`cjk_fonts`), and Settings' Language row.
pub fn apply_to_window(app: &AppWindow, setting: &str) {
    let l = i18n::current();
    // The source (English (UK)) is Slint's default language, "".
    let slint_code = if l.code == i18n::SOURCE.code { "" } else { l.code };
    // Before the text changes: Han characters in this language's forms.
    crate::cjk_fonts::apply(app, l.code, &system_languages());
    if let Err(e) = slint::select_bundled_translation(slint_code) {
        log::warn!("language {}: the window's text stays in English ({e:?})", l.code);
    }
    app.global::<Chrome>().set_language_label(label(setting).into());
}

/// What Settings' Language row shows: "System", or the language chosen, by its own name.
fn label(setting: &str) -> String {
    match i18n::by_code(setting) {
        Some(l) if !setting.is_empty() => l.name.to_owned(),
        _ => system_label(),
    }
}

/// "System (Français)": the language the system's own list gives here, by its own name.
fn system_label() -> String {
    format!("{} ({})", tr!("System"), i18n::system_choice(&system_languages()).name)
}

/// The Language row's menu, at a window point: System, then each language by its own name.
pub fn open_menu(st: &Rc<State>, x: f32, y: f32) {
    let setting = st.settings.borrow().language.clone();
    let chosen = i18n::by_code(&setting).filter(|_| !setting.is_empty());
    let mut v = Vec::new();
    let system = system_label();
    v.push(if chosen.is_none() { Entry::Checked { label: system, act: Act::SetLanguage(String::new()) } } else { Entry::Item { label: system, act: Act::SetLanguage(String::new()) } });
    v.push(Entry::Separator);
    for l in i18n::offered() {
        let (label, act) = (l.name.to_owned(), Act::SetLanguage(l.code.to_owned()));
        v.push(if chosen.is_some_and(|c| c.code == l.code) { Entry::Checked { label, act } } else { Entry::Item { label, act } });
    }
    crate::menus::show_entries(st, v, x, y);
}

/// A language chosen in the menu ("" for System): saved, and shown at once.
pub fn choose(st: &Rc<State>, code: String) {
    {
        let mut s = st.settings.borrow_mut();
        if s.language == code {
            return;
        }
        s.language = code;
    }
    st.save_settings_soon();
    let setting = st.settings.borrow().language.clone();
    let before = i18n::current().code;
    init(&setting);
    let Some(app) = st.app.upgrade() else { return };
    apply_to_window(&app, &setting);
    if i18n::current().code != before {
        refresh(st, &app);
    }
}

/// Everything Rust wrote into the window, written again in the language now in use. Slint's
/// own text (`@tr`) follows by itself.
fn refresh(st: &Rc<State>, app: &AppWindow) {
    crate::set_platform_words(app);
    crate::refresh_words(st);
    st.themes.borrow().publish(app, &st.settings.borrow());
    // The page's name in the title bar, whichever page is open (Settings, where the language
    // is chosen, or another through the bench).
    crate::views::language_changed(st);
    // Plugins write their own text: they are told, to show their pages again in it.
    crate::plugins::language_changed(st);
}

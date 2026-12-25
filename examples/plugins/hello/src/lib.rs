//! An example plugin (README.md): a page with a button that counts its presses. The count is
//! kept in the plugin's storage, so it lasts from one run of the app to the next.

use marquee_plugin::ui::{button, section, text};
use marquee_plugin::{Action, Event, Plugin, notify, show_page, storage};

#[derive(Default)]
struct Hello {
    presses: u64,
}

impl Hello {
    /// The page as it is now (the manifest's `[[pages]]` declares it).
    fn page(&self) -> Action {
        let said = match self.presses {
            0 => "Not pressed yet.".to_string(),
            1 => "Pressed once.".to_string(),
            n => format!("Pressed {n} times."),
        };
        show_page("hello", vec![section("Hello from a plugin", vec![text(said), button("press", "Press me")])])
    }
}

impl Plugin for Hello {
    fn event(&mut self, event: Event) -> Vec<Action> {
        match event {
            Event::Started { .. } => {
                self.presses = storage::get("presses").and_then(|n| n.parse().ok()).unwrap_or(0);
                marquee_plugin::info(&format!("started; pressed {} times before", self.presses));
                vec![self.page()]
            }
            Event::PageOpened { .. } => vec![self.page()],
            Event::Pressed { id, .. } if id == "press" => {
                self.presses += 1;
                if storage::set("presses", &self.presses.to_string()).is_err() {
                    marquee_plugin::warn("the count was not kept");
                }
                vec![self.page(), notify(format!("Hello, press number {}", self.presses))]
            }
            _ => vec![],
        }
    }
}

marquee_plugin::export!(Hello);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presses_are_counted_and_kept() {
        let mut hello = Hello::default();
        hello.event(Event::Started { api: 1 });
        let pressed = || Event::Pressed { page: "hello".into(), id: "press".into() };
        hello.event(pressed());
        let actions = hello.event(pressed());
        assert_eq!(actions[1], notify("Hello, press number 2"));
        let mut again = Hello::default();
        again.event(Event::Started { api: 1 });
        assert_eq!(again.presses, 2);
    }
}

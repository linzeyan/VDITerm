//! The computers in the ssh configuration of WSL.

use std::thread;

use winit::event_loop::EventLoopProxy;
use winit::keyboard::{Key, NamedKey};

use crate::bar::{self, Popup};
use crate::session::Message;
use crate::shell::{self, WSL};
use crate::shortcuts::Command;
use crate::{App, type_into};

/// The files that it includes come after it.
const READ: &str =
    r#"cd ~/.ssh && cat config $(sed -n "s|~/|$HOME/|g; s/^[[:space:]]*[Ii]nclude[[:space:]]\{1,\}//p" config)"#;

/// Read the names, and send them when they are there: WSL may have to start first.
fn read(app: EventLoopProxy<Message>) {
    thread::spawn(move || {
        let text = shell::in_wsl(READ).output().map(|out| String::from_utf8_lossy(&out.stdout).into_owned());
        let _ = app.send_event(Message::Hosts(names(&text.unwrap_or_default())));
    });
}

fn names(config: &str) -> Vec<String> {
    let mut found = Vec::new();
    for line in config.lines() {
        let mut words = line.split(|c: char| c.is_whitespace() || c == '=').filter(|word| !word.is_empty());
        if !words.next().is_some_and(|word| word.eq_ignore_ascii_case("host")) {
            continue;
        }
        // Names with other characters are patterns, or not safe to type into a shell.
        let name = |word: &&str| {
            !word.starts_with('-') && word.chars().all(|c| c.is_ascii_alphanumeric() || "._-@".contains(c))
        };
        for word in words.map(|word| word.trim_matches('"')).filter(name) {
            if !found.iter().any(|known| known == word) {
                found.push(word.into());
            }
        }
    }
    found
}

/// The names with all the words of `filter` in them.
pub fn matching<'a>(names: &'a [String], filter: &str) -> Vec<&'a str> {
    let filter = filter.to_lowercase();
    let fits = |name: &&str| filter.split_whitespace().all(|word| name.to_lowercase().contains(word));
    names.iter().map(String::as_str).filter(fits).collect()
}

impl App {
    /// Show the list, or close it.
    pub fn show_hosts(&mut self) {
        read(self.proxy.clone());
        if let Some(gui) = &mut self.gui {
            let open = matches!(gui.bar.popup, Some(Popup::Hosts { .. }));
            gui.bar.popup = (!open).then_some(bar::ALL_HOSTS);
        }
        self.repaint();
    }

    pub fn hosts_key(&mut self, key: &Key, command: Option<Command>) {
        let commanding = self.modifiers.control_key() || self.modifiers.alt_key();
        let hosts = self.hosts.as_deref().unwrap_or_default();
        let Some(popup) = self.gui.as_mut().and_then(|gui| gui.bar.popup.as_mut()) else { return };
        let count = bar::matches(hosts, popup);
        match key {
            _ if command == Some(Command::Hosts) => return self.show_hosts(),
            Key::Named(NamedKey::Escape) => return self.show_hosts(),
            Key::Named(NamedKey::ArrowUp) => popup.mark(-1, count),
            Key::Named(NamedKey::ArrowDown) => popup.mark(1, count),
            Key::Named(NamedKey::Enter) => {
                if let Some(host) = bar::host(hosts, popup).map(String::from) {
                    self.connect(&host);
                }
                return;
            }
            _ => {
                if let Popup::Hosts { filter, marked, top } = popup {
                    type_into(filter, key, commanding);
                    (*marked, *top) = (0, 0);
                }
            }
        }
        self.repaint_bar();
    }

    /// Open a tab with ssh. It is typed into a shell, which stays when the connection ends.
    pub fn connect(&mut self, host: &str) {
        self.gui.iter_mut().for_each(|gui| gui.bar.popup = None);
        if let Some(session) = self.open(WSL, "") {
            session.first = Some(format!("ssh {host}\r"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_read_and_patterns_are_not() {
        let config = "# Host no\nHost web db-1  \"db-2\"\n  HostName 10.0.0.1\nhost = me@x\nHost * !web a?c $(rm) -oX\nHost web\n";
        let names = names(config);
        assert_eq!(names, ["web", "db-1", "db-2", "me@x"]);
        assert_eq!(matching(&names, ""), ["web", "db-1", "db-2", "me@x"]);
        assert_eq!(matching(&names, "2 DB"), ["db-2"]);
    }
}

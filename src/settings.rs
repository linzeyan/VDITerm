use std::fs::File;
use std::io::{self, ErrorKind, Write};
use std::ops::RangeInclusive;
use std::path::PathBuf;

use alacritty_terminal::vte::ansi::CursorShape;

use crate::screen::{THEMES, Theme};
use crate::shell::{SHELLS, Shell};
use crate::shortcuts::{Chord, Command, SHORTCUTS};

/// Width of a character in pixels, before display scaling. Whole pixels keep lines and boxes joined up.
pub const CELL: RangeInclusive<u32> = 6..=18;

/// Height of a line, as a percentage of what the font asks for.
pub const LINE_HEIGHT: RangeInclusive<u32> = 80..=200;

/// Pixels between characters, before display scaling.
pub const LETTER_SPACING: RangeInclusive<u32> = 0..=8;

/// Pixels between the text and the edge of its pane, before display scaling.
pub const PADDING: RangeInclusive<u32> = 0..=20;

/// The width of the list of files, before display scaling.
pub const FILES: RangeInclusive<u32> = 180..=600;

pub const CURSORS: [(&str, CursorShape); 3] =
    [("方塊", CursorShape::Block), ("直線", CursorShape::Beam), ("底線", CursorShape::Underline)];

/// How many lines above the screen a pane can keep.
pub const SCROLLBACK: [usize; 4] = [10_000, 50_000, 100_000, 200_000];

/// One `name=value` per line in the file.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub cell: u32,
    pub line_height: u32,
    pub letter_spacing: u32,
    pub padding: u32,
    /// For programs that do not ask for one.
    pub cursor: CursorShape,
    /// Whether the list of files is open.
    pub files: bool,
    pub files_width: u32,
    /// Started with the window and with the first shortcut.
    pub shell: Shell,
    /// The programs that the user added to the shells.
    pub programs: Vec<Shell>,
    pub theme: &'static Theme,
    /// Empty until the user chooses one.
    pub font: String,
    pub scrollback: usize,
    /// Whether to ask before closing something with a program that is running.
    pub ask: bool,
    /// Whether newer versions are installed without asking.
    pub update: bool,
    /// Whether virtual machines are in the menu.
    pub vms: bool,
    /// Where vm.exe is. Empty until the user chooses one.
    pub vm_program: String,
    /// The keys for each of `SHORTCUTS`.
    pub keys: Vec<Option<Chord>>,
}

impl Default for Settings {
    fn default() -> Self {
        let keys = SHORTCUTS.iter().map(|(_, _, keys)| Chord::parse(keys)).collect();
        Self {
            cell: 9,
            line_height: 100,
            letter_spacing: 0,
            padding: 8,
            cursor: CursorShape::Block,
            files: false,
            files_width: 280,
            shell: SHELLS[0],
            programs: Vec::new(),
            theme: &THEMES[0],
            font: String::new(),
            scrollback: 100_000,
            ask: true,
            update: true,
            vms: false,
            vm_program: String::new(),
            keys,
        }
    }
}

impl Settings {
    pub fn load() -> io::Result<Self> {
        Ok(Self::parse(&Saved::load()?.settings))
    }

    pub fn save(&self) -> io::Result<()> {
        Saved { settings: self.text(), ..Saved::load()? }.save()
    }

    pub fn command(&self, chord: Chord) -> Option<Command> {
        self.keys.iter().position(|keys| *keys == Some(chord)).map(|row| SHORTCUTS[row].0)
    }

    pub fn keys_of(&self, command: Command) -> Option<Chord> {
        SHORTCUTS.iter().position(|shortcut| shortcut.0 == command).and_then(|row| self.keys[row])
    }

    /// Give a shortcut these keys, and take them away from the one that had them.
    pub fn bind(&mut self, row: usize, chord: Option<Chord>) {
        self.keys.iter_mut().filter(|keys| **keys == chord).for_each(|keys| *keys = None);
        self.keys[row] = chord;
    }

    fn text(&self) -> String {
        let Self { cell, line_height, letter_spacing, padding, cursor, files, files_width, .. } = self;
        let Self { shell, theme, font, scrollback, ask, update, vms, vm_program, .. } = self;
        let (shell, theme) = (shell.saved(), theme.name);
        let cursor = CURSORS.iter().find(|(_, shape)| shape == cursor).map_or("", |(name, _)| name);
        let mut text = format!("cell={cell}\nline_height={line_height}\nletter_spacing={letter_spacing}\n");
        text += &format!("padding={padding}\ncursor={cursor}\nfiles={files}\nfiles_width={files_width}\n");
        text += &format!("shell={shell}\ncolors={theme}\nfont={font}\nscrollback={scrollback}\n");
        text += &format!("ask={ask}\nupdate={update}\nvms={vms}\nvm_program={vm_program}\n");
        self.programs.iter().for_each(|program| text += &format!("program={}\n", program.saved()));
        for ((_, name, default), keys) in SHORTCUTS.iter().zip(&self.keys) {
            let keys = keys.map_or(String::new(), |keys| keys.to_string());
            if keys != *default {
                text += &format!("{name}={keys}\n");
            }
        }
        text
    }

    /// Anything missing or unknown keeps its default.
    fn parse(text: &str) -> Self {
        let mut settings = Self::default();
        for (name, value) in text.lines().filter_map(|line| line.split_once('=')) {
            let (name, value) = (name.trim(), value.trim());
            let within =
                |range: RangeInclusive<u32>, old| value.parse().ok().filter(|n| range.contains(n)).unwrap_or(old);
            match name {
                "cell" => settings.cell = within(CELL, settings.cell),
                "line_height" => settings.line_height = within(LINE_HEIGHT, settings.line_height),
                "padding" => settings.padding = within(PADDING, settings.padding),
                "cursor" => {
                    let cursor = CURSORS.iter().find(|(name, _)| *name == value);
                    settings.cursor = cursor.map_or(settings.cursor, |(_, shape)| *shape);
                }
                "files" => settings.files = value == "true",
                "ask" => settings.ask = value != "false",
                "update" => settings.update = value != "false",
                "vms" => settings.vms = value == "true",
                "vm_program" => settings.vm_program = value.into(),
                "files_width" => settings.files_width = within(FILES, settings.files_width),
                "letter_spacing" => settings.letter_spacing = within(LETTER_SPACING, settings.letter_spacing),
                "shell" => settings.shell = Shell::from_saved(value).unwrap_or(settings.shell),
                "program" => {
                    let program = Shell::from_saved(value).filter(Shell::is_chosen);
                    settings.programs.extend(program.filter(|program| !settings.programs.contains(program)));
                }
                "colors" => settings.theme = THEMES.iter().find(|t| t.name == value).unwrap_or(settings.theme),
                "font" => settings.font = value.into(),
                "scrollback" => {
                    let lines = value.parse().ok().filter(|lines| (SCROLLBACK[0]..=SCROLLBACK[3]).contains(lines));
                    settings.scrollback = lines.unwrap_or(settings.scrollback);
                }
                _ => {
                    let row = SHORTCUTS.iter().position(|shortcut| shortcut.1 == name);
                    let chord = Chord::parse(value);
                    if let Some(row) = row.filter(|_| chord.is_some() || value.is_empty()) {
                        settings.bind(row, chord);
                    }
                }
            }
        }
        settings.hide_machines();
        settings
    }

    /// Use another shell if the default one is a virtual machine and those are off.
    pub fn hide_machines(&mut self) {
        if self.shell.is_machine() && !self.vms {
            self.shell = SHELLS[0];
        }
    }
}

/// settings.txt next to the program: the settings, then the tabs of the last time.
///
/// To change one of them, load both first: another window may have changed the other.
#[derive(Debug, Default, PartialEq)]
pub struct Saved {
    pub settings: String,
    pub tabs: String,
}

impl Saved {
    pub fn load() -> io::Result<Self> {
        match std::fs::read_to_string(file()?) {
            Ok(text) => Ok(Self::parse(&text)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    pub fn save(&self) -> io::Result<()> {
        // All at once, because the computer can be switched off at any moment.
        let new = file()?.with_extension("new");
        let mut written = File::create(&new)?;
        written.write_all(self.text().as_bytes())?;
        written.sync_all()?;
        drop(written);
        std::fs::rename(new, file()?)
    }

    fn text(&self) -> String {
        format!("{}\n\n{}\n", self.settings.trim_end(), self.tabs.trim_end())
    }

    fn parse(text: &str) -> Self {
        let of_tabs = |line: &&str| ["tab\t", "pane\t", "split\t"].iter().any(|kind| line.starts_with(kind));
        let (tabs, settings): (Vec<_>, Vec<_>) = text.lines().partition(of_tabs);
        Self { settings: settings.join("\n").trim_end().into(), tabs: tabs.join("\n") }
    }
}

fn file() -> io::Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name("settings.txt"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(name: &str) -> usize {
        SHORTCUTS.iter().position(|shortcut| shortcut.1 == name).unwrap()
    }

    #[test]
    fn what_is_saved_is_what_is_loaded() {
        for theme in &THEMES {
            let font = "細明體".into();
            let mut settings =
                Settings { cell: 12, shell: SHELLS[1], theme, font, scrollback: 30_000, ..Settings::default() };
            (settings.line_height, settings.letter_spacing, settings.padding) = (130, 2, 4);
            (settings.cursor, settings.files, settings.files_width) = (CursorShape::Beam, true, 300);
            (settings.ask, settings.update) = (false, false);
            settings.bind(row("搜尋"), Chord::parse("Ctrl+="));
            settings.bind(row("分頁 9"), None);
            // Two shortcuts that swapped keys.
            settings.bind(row("左右分割"), Chord::parse("Alt+Shift+D"));
            settings.bind(row("上下分割"), Chord::parse("Alt+D"));
            settings.programs = vec![Shell::chosen("nu", r"D:\a=b\nu.exe"), Shell::chosen("nu（c）", r"D:\c\nu.exe")];
            settings.shell = settings.programs[1];
            assert_eq!(Settings::parse(&settings.text()), settings);
            (settings.vms, settings.shell) = (true, Shell::machine("dev"));
            settings.vm_program = r"D:\我的 程式\vm.exe".into();
            assert_eq!(Settings::parse(&settings.text()), settings);
            settings.vms = false;
            assert_eq!(Settings::parse(&settings.text()).shell, SHELLS[0], "it is not to be seen");
        }
    }

    #[test]
    fn settings_and_tabs_share_a_file() {
        let saved = Saved {
            settings: Settings::default().text().trim_end().into(),
            tabs: "tab\ttrue\tscrollback=1\npane\tWSL\ttrue\t/a=b".into(),
        };
        assert_eq!(Saved::parse(&saved.text()), saved);
        assert_eq!(Settings::parse(&saved.text()), Settings::default());
        // A setting added at the end by hand.
        let more = Saved::parse(&(saved.text() + "scrollback=30000\r\n"));
        assert_eq!((Settings::parse(&more.settings).scrollback, more.tabs), (30_000, saved.tabs));
    }

    #[test]
    fn a_damaged_file_cannot_make_the_window_unusable() {
        let damaged = "cell=0\nline_height=0\nletter_spacing=-1\npadding=x\ncursor=x\nfiles=x\nfiles_width=1\nshell=\ncolors=Pink\nscrollback=99999001\nask=x\nupdate=x\nprogram=WSL\nprogram=\nprogram=nu|\nnonsense\n搜尋=x\nNo such shortcut=Ctrl+T\n";
        assert_eq!(Settings::parse(damaged), Settings::default());
        assert_eq!(Settings::parse("cell=100000\r\nshell=PowerShell\r\n").cell, 9);
        assert_eq!(Settings::parse("cell=100000\r\nshell=PowerShell\r\n").shell, SHELLS[1]);
    }

    #[test]
    fn keys_belong_to_one_shortcut_at_a_time() {
        let mut settings = Settings::default();
        let keys = Chord::parse("Ctrl+1").unwrap();
        assert_eq!(settings.command(keys), Some(Command::Tab(0)));
        settings.bind(row("搜尋"), Some(keys));
        assert_eq!(settings.command(keys), Some(Command::Find));
        assert_eq!(settings.keys[row("分頁 1")], None);
        assert_eq!(settings.command(Chord::parse("Ctrl+Shift+F").unwrap()), None);
    }
}

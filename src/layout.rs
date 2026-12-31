//! The tabs and panes, kept in a file so they come back the next time.

use std::io;

use crate::panes::Tree;
use crate::settings;
use crate::shell::{Shell, is_near};

#[derive(Debug, PartialEq)]
pub struct Tab {
    pub tree: Tree,
    pub focus: usize,
    /// Given by the user. Empty to show the title of the program.
    pub name: String,
}

/// Keeps the tabs in the file with the settings. Only one window at a time does.
pub struct Store {
    text: String,
    _claim: Claim,
}

impl Store {
    /// None if another window does it.
    pub fn open() -> Option<Self> {
        let text = settings::Saved::load().ok()?.tabs;
        Some(Self { text, _claim: claim()? })
    }

    pub fn load(&self) -> Option<Saved> {
        read(&self.text)
    }

    pub fn save(&mut self, text: String) -> io::Result<()> {
        if text != self.text {
            settings::Saved { tabs: text.clone(), ..settings::Saved::load()? }.save()?;
            self.text = text;
        }
        Ok(())
    }
}

#[cfg(windows)]
type Claim = std::os::windows::io::OwnedHandle;
#[cfg(not(windows))]
type Claim = ();

/// None if another window of the program in this folder has it.
#[cfg(windows)]
fn claim() -> Option<Claim> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let mut folder = DefaultHasher::new();
    std::env::current_exe().map(|path| path.as_os_str().to_ascii_lowercase()).ok().hash(&mut folder);
    let name: Vec<u16> = format!("VDITerm {:x}", folder.finish()).encode_utf16().chain([0]).collect();
    unsafe {
        let mutex = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        let taken = GetLastError() == ERROR_ALREADY_EXISTS;
        // Closed when another window has it, or it would stay after that one has ended.
        (!mutex.is_null()).then(|| Claim::from_raw_handle(mutex)).filter(|_| !taken)
    }
}

#[cfg(not(windows))]
fn claim() -> Option<Claim> {
    Some(())
}

#[derive(Debug, PartialEq)]
pub struct Saved {
    pub tabs: Vec<Tab>,
    pub active: usize,
    /// The shell and folder of each pane, by its id in the trees.
    pub panes: Vec<(Shell, String)>,
}

/// Behind each folder. Versions up to 0.6.2 did not write it, and took folders of other computers from any output.
const CHECKED: &str = "checked";

/// One line for each tab, then its panes from left to right, with a line before every two that share a space.
pub fn write(tabs: &[Tab], active: usize, pane: impl Fn(usize) -> (Shell, String)) -> String {
    fn lines(tree: &Tree, focus: usize, pane: &impl Fn(usize) -> (Shell, String), text: &mut String) {
        match tree {
            Tree::Pane(id) | Tree::Folded(id) => {
                let (shell, folder) = pane(*id);
                *text += &format!("pane\t{}\t{}\t{}\t{CHECKED}\n", shell.saved(), *id == focus, one_line(&folder));
            }
            Tree::Split { beside, share, halves } => {
                *text += &format!("split\t{beside}\t{share}\n");
                halves.iter().for_each(|half| lines(half, focus, pane, text));
            }
        }
    }
    let mut text = String::new();
    for (i, tab) in tabs.iter().enumerate() {
        text += &format!("tab\t{}\t{}\n", i == active, one_line(&tab.name));
        lines(&tab.tree, tab.focus, &pane, &mut text);
    }
    text
}

fn one_line(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

pub fn read(text: &str) -> Option<Saved> {
    fn tree<'a>(
        lines: &mut impl Iterator<Item = &'a str>,
        panes: &mut Vec<(Shell, String)>,
        focus: &mut usize,
    ) -> Option<Tree> {
        let mut fields = lines.next()?.split('\t');
        match (fields.next()?, fields.next()?, fields.next()?) {
            ("pane", shell, focused) => {
                if focused == "true" {
                    *focus = panes.len();
                }
                let (shell, folder) = (Shell::from_saved(shell)?, fields.next()?);
                let near = is_near(folder, fields.next() == Some(CHECKED));
                panes.push((shell, if near { folder.into() } else { String::new() }));
                Some(Tree::Pane(panes.len() - 1))
            }
            ("split", beside, share) => {
                let share = share.parse().ok().filter(|share| (0.01..=0.99).contains(share))?;
                let halves = Box::new([tree(lines, panes, focus)?, tree(lines, panes, focus)?]);
                Some(Tree::Split { beside: beside == "true", share, halves })
            }
            _ => None,
        }
    }
    let (mut tabs, mut active, mut panes) = (Vec::new(), 0, Vec::new());
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let (chosen, name) = line.strip_prefix("tab\t")?.split_once('\t')?;
        if chosen == "true" {
            active = tabs.len();
        }
        let mut focus = panes.len();
        let tree = tree(&mut lines, &mut panes, &mut focus)?;
        tabs.push(Tab { tree, focus, name: name.into() });
    }
    (!tabs.is_empty()).then_some(Saved { tabs, active, panes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::SHELLS;

    #[test]
    fn what_is_saved_comes_back() {
        let mut tree = Tree::Pane(0);
        tree.split(0, 1, true);
        tree.split(1, 2, false);
        let area = crate::panes::Area { x: 0, y: 0, w: 1000, h: 1000 };
        tree.drag(area, 1, (300.0, 0.0), (10, 10));
        let tabs = vec![
            Tab { tree, focus: 1, name: "後端 log".into() },
            Tab { tree: Tree::Pane(3), focus: 3, name: String::new() },
        ];
        let folders = ["/home/me/中文 x", "", r"\\nas\work", "/"];
        let shells = [SHELLS[0], SHELLS[1], SHELLS[0], Shell::machine("dev")];
        let panes: Vec<_> = shells.into_iter().zip(folders.map(String::from)).collect();
        let text = write(&tabs, 1, |id| panes[id].clone());
        assert_eq!(read(&text), Some(Saved { tabs, active: 1, panes }));
    }

    /// They come back at the next start, before the user does anything.
    #[test]
    fn regression_fb20261231a_tabs_from_before_name_no_other_computer() {
        let folder = |saved: &str| {
            let text = format!("tab\ttrue\t\npane\tPowerShell\ttrue\t{saved}\n");
            read(&text).unwrap().panes.remove(0).1
        };
        assert_eq!(
            [r"\\h.example\s", "//h.example/s", r"\\?\UNC\h.example\s", r"\??\UNC\h.example\s"].map(folder),
            [""; 4]
        );
        assert_eq!(
            [r"C:\src", "/home/me", "", r"\\wsl$\Ubuntu"].map(folder),
            [r"C:\src", "/home/me", "", r"\\wsl$\Ubuntu"]
        );
    }

    #[test]
    fn a_folded_pane_is_saved_like_the_others() {
        let mut tree = Tree::Pane(0);
        tree.split(0, 1, true);
        let mut tabs = [Tab { tree, focus: 1, name: String::new() }];
        let text = |tabs: &[Tab]| write(tabs, 0, |id| (SHELLS[id], "/".into()));
        let before = text(&tabs);
        tabs[0].tree.show(|id| id == 1);
        assert_eq!(text(&tabs), before);
    }

    #[test]
    fn a_damaged_file_is_ignored() {
        let good = "tab\ttrue\t\nsplit\ttrue\t0.5\npane\tWSL\ttrue\t/\npane\tWSL\tfalse\t/\n";
        assert!(read(good).is_some());
        for (from, to) in [("0.5", "NaN"), ("0.5", "7"), ("WSL", "Fish"), ("tab", "tub"), ("pane\tWSL\tfalse\t/\n", "")]
        {
            assert_eq!(read(&good.replace(from, to)), None, "{to}");
        }
        assert_eq!(read(""), None);
        assert_eq!(read("\0\0\0\0"), None);
    }
}

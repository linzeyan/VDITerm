//! The files in the folder of a shell. A thread reads them, because a disk or WSL can be slow.

use std::collections::{BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::thread;

use winit::keyboard::{Key, NamedKey};

use crate::session::{Message, Session};
use crate::settings::Settings;
use crate::shell::{self, Shell, WSL};
use crate::{App, keys, paths, set_clipboard, type_into, vms};

/// Reads the name of a folder from each line, and prints its path, then a letter for the kind, `./` and the name of
/// each thing in it. An empty name ends the list. Windows itself cannot follow the links of Linux. Only links are
/// looked at one by one, because that takes more than a millisecond each on the disks of Windows.
const LIST: &str = r#"
while IFS= read -r d; do
  case $d in '' | '~' | '~/'*) d=$HOME${d#\~} ;; esac
  if cd -- "$d" 2>/dev/null; then
    printf '%s\0' "$PWD"
    find . -mindepth 1 -maxdepth 1 -type d -exec printf 'd%s\0' {} + -o -type l -exec sh -c '
      for f; do [ -d "$f" ] && k=d || k=l; printf "$k%s\0" "$f"; done' sh {} + -o -exec printf 'f%s\0' {} + 2>/dev/null
  fi
  printf '\0'
done"#;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    name: String,
    folder: bool,
}

pub struct Listing {
    /// The folder as it was asked for.
    asked: String,
    /// Its path, and what is in it. None if it cannot be read.
    found: Option<(String, Vec<Entry>)>,
}

/// A line of the list on the screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub path: String,
    pub name: String,
    pub depth: usize,
    pub folder: bool,
    pub unfolded: bool,
}

/// What the user can do with the list.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    Choose(String),
    /// Show or hide what is in a folder.
    Fold(String),
    /// Type the path into the terminal.
    Insert(String),
    Copy(String),
    /// Send the shell to a folder.
    Enter(String),
    /// Open a new tab in a folder.
    Tab(String),
    /// Start the list at a folder, without the shell.
    Root(String),
    Reveal(String),
    Up,
    Refresh,
    /// Start the list at the folder of the shell again, and stay with it.
    Follow,
    /// Type another folder.
    Edit,
}

struct Reader {
    _child: Child,
    ask: ChildStdin,
    answers: BufReader<ChildStdout>,
}

impl Reader {
    fn start(shell: Shell) -> Option<Self> {
        let mut linux = if shell == WSL { shell::in_wsl(LIST) } else { vms::run(shell.name, &["sh", "-c", LIST]) };
        let mut child = linux.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
        let (ask, answers) = (child.stdin.take()?, BufReader::new(child.stdout.take()?));
        Some(Self { _child: child, ask, answers })
    }

    /// The outer None means that it does not work any more.
    fn list(&mut self, folder: &str) -> Option<Option<(String, Vec<Entry>)>> {
        writeln!(self.ask, "{folder}").ok()?;
        let mut names = Vec::new();
        loop {
            let mut name = Vec::new();
            self.answers.read_until(0, &mut name).ok()?;
            if name.pop() != Some(0) {
                return None;
            }
            if name.is_empty() {
                break;
            }
            names.push(String::from_utf8_lossy(&name).into_owned());
        }
        let mut names = names.into_iter();
        let path = names.next();
        let entries = names.map(|name| Entry { folder: name.starts_with('d'), name: name[3..].into() }).collect();
        Some(path.map(|path| (path, entries)))
    }
}

/// What is in a folder of Windows.
fn list(folder: &str) -> Option<(String, Vec<Entry>)> {
    let path = match folder.strip_prefix('~').unwrap_or(folder) {
        rest if rest.len() < folder.len() || rest.is_empty() => {
            std::env::home_dir()?.join(rest.trim_start_matches(['\\', '/']))
        }
        path => path.into(),
    };
    let entries = path.read_dir().ok()?.flatten();
    let entry = |entry: std::fs::DirEntry| Entry {
        folder: entry.file_type().is_ok_and(|kind| kind.is_dir() || links_to_folder(kind, &entry.path())),
        name: entry.file_name().to_string_lossy().into_owned(),
    };
    Some((path.to_string_lossy().into_owned(), entries.map(entry).collect()))
}

/// Does not follow the link, because Windows signs in to the computer that it leads to. A link to another computer is
/// not a folder here.
#[cfg(windows)]
fn links_to_folder(kind: std::fs::FileType, link: &Path) -> bool {
    use std::os::windows::fs::FileTypeExt;
    use std::path::{Component, Prefix::*};
    let away = |to: std::path::PathBuf| match to.components().next() {
        Some(Component::Prefix(start)) => {
            matches!(start.kind(), UNC(server, _) | VerbatimUNC(server, _) if !shell::is_wsl(&server.to_string_lossy()))
        }
        _ => false,
    };
    kind.is_symlink_dir() && link.read_link().is_ok_and(|to| !away(to))
}

#[cfg(not(windows))]
fn links_to_folder(kind: std::fs::FileType, link: &Path) -> bool {
    kind.is_symlink() && link.is_dir()
}

/// Answers until it is dropped.
struct Lister(Sender<(Shell, String)>);

impl Lister {
    fn start(answer: impl Fn(Listing) + Send + 'static) -> Self {
        let (ask, asked) = channel::<(Shell, String)>();
        thread::spawn(move || {
            let mut readers = HashMap::new();
            for (shell, folder) in asked {
                let found = if shell.is_linux() {
                    let reader = readers.remove(shell.name).or_else(|| Reader::start(shell));
                    let answer = reader.and_then(|mut reader| Some((reader.list(&folder)?, reader)));
                    answer.and_then(|(found, reader)| {
                        readers.insert(shell.name, reader);
                        found
                    })
                } else {
                    list(&folder)
                };
                answer(Listing { asked: folder, found });
            }
        });
        Self(ask)
    }
}

/// The list next to the terminal. Nothing is read while it is closed.
#[derive(Default)]
pub struct Files {
    lister: Option<Lister>,
    /// The shell whose files they are, and the folder it was in when the list last followed it.
    of: Option<(Shell, String)>,
    /// Where the list starts.
    pub root: String,
    /// Whether the user chose another folder than that of the shell.
    pub apart: bool,
    /// Whether that folder cannot be read.
    pub missing: bool,
    unfolded: BTreeSet<String>,
    known: HashMap<String, Vec<Entry>>,
    pub rows: Vec<Row>,
    pub chosen: Option<String>,
    /// The path the user is typing.
    pub typing: Option<String>,
}

impl Files {
    pub fn open(answer: impl Fn(Listing) + Send + 'static) -> Self {
        Self { lister: Some(Lister::start(answer)), ..Self::default() }
    }

    fn ask(&self, folder: &str) {
        if let (Some(lister), Some((shell, _))) = (&self.lister, &self.of) {
            let _ = lister.0.send((*shell, folder.into()));
        }
    }

    /// Show the folder of the shell the user is in, unless the user chose another one in the same shell.
    pub fn follow(&mut self, shell: Shell, folder: &str) {
        let same = self.of.as_ref().is_some_and(|(before, _)| *before == shell);
        let moved = self.of.as_ref().is_none_or(|(_, before)| before != folder);
        // The same path is another folder there.
        if !same && shell.is_linux() && self.of.as_ref().is_some_and(|(before, _)| before.is_linux()) {
            self.known.clear();
            self.unfolded.clear();
            self.rows.clear();
        }
        self.of = Some((shell, folder.into()));
        if !same || moved && !self.apart {
            self.apart = false;
            self.go(folder);
        } else {
            self.refresh();
        }
    }

    fn go(&mut self, folder: &str) {
        self.root = folder.into();
        self.missing = false;
        self.typing = None;
        self.refresh();
        if self.known.contains_key(folder) {
            self.arrange();
        }
    }

    /// Start at a folder of the user's choice.
    pub fn choose(&mut self, folder: &str) {
        self.apart = true;
        self.go(folder);
    }

    /// Go back to the folder of the shell.
    pub fn rejoin(&mut self) {
        self.apart = false;
        if let Some((_, folder)) = self.of.clone() {
            self.go(&folder);
        }
    }

    /// Whether the folder was read and has nothing in it.
    pub fn empty(&self) -> bool {
        !self.missing && self.known.get(&self.root).is_some_and(Vec::is_empty)
    }

    /// While the user types a path.
    pub fn key(&mut self, key: &Key, command: bool) {
        match key {
            Key::Named(NamedKey::Escape) => self.typing = None,
            Key::Named(NamedKey::Enter) => {
                let path = self.typing.take().unwrap_or_default();
                self.choose(path.trim());
            }
            _ => self.typing.iter_mut().for_each(|path| type_into(path, key, command)),
        }
    }

    pub fn refresh(&self) {
        self.ask(&self.root);
        self.rows.iter().filter(|row| row.unfolded && row.path != self.root).for_each(|row| self.ask(&row.path));
    }

    pub fn fold(&mut self, folder: String) {
        if !self.unfolded.remove(&folder) {
            self.ask(&folder);
            self.unfolded.insert(folder);
        }
        self.arrange();
    }

    pub fn answer(&mut self, Listing { asked, found }: Listing) {
        let root = asked == self.root;
        match found {
            Some((path, mut entries)) => {
                entries.sort_by_cached_key(|entry| (!entry.folder, entry.name.to_lowercase()));
                let folder = if root { path } else { asked };
                if root {
                    self.root.clone_from(&folder);
                    self.missing = false;
                }
                self.known.insert(folder, entries);
            }
            None => {
                self.missing |= root;
                self.known.remove(&asked);
            }
        }
        self.arrange();
    }

    fn arrange(&mut self) {
        fn add(files: &Files, folder: &str, depth: usize, rows: &mut Vec<Row>) {
            for Entry { name, folder: is_folder } in files.known.get(folder).into_iter().flatten() {
                let path = paths::join(folder, name);
                let unfolded = *is_folder && files.unfolded.contains(&path);
                rows.push(Row { path: path.clone(), name: name.clone(), depth, folder: *is_folder, unfolded });
                if unfolded {
                    add(files, &path, depth + 1, rows);
                }
            }
        }
        let mut rows = Vec::new();
        add(self, &self.root, 0, &mut rows);
        self.rows = rows;
    }
}

/// Show it in the File Explorer of Windows.
fn reveal(path: String, shell: Shell) {
    thread::spawn(move || {
        let path = if shell.is_linux() {
            let mut linux = match shell {
                WSL => shell::in_wsl(&format!("wslpath -w {}", paths::quoted(&path, WSL))),
                machine => vms::run(machine.name, &["wslpath", "-w", &path]),
            };
            linux.output().map(|out| String::from_utf8_lossy(&out.stdout).trim_end().to_string()).unwrap_or_default()
        } else {
            path
        };
        let show = show(&path);
        #[cfg(windows)]
        if let Some(show) = show {
            use std::os::windows::process::CommandExt;
            let _ = std::process::Command::new("explorer.exe").raw_arg(show).spawn();
        }
        #[cfg(not(windows))]
        drop(show);
    });
}

/// What explorer.exe is started with. Nothing if the path could be more than one argument.
fn show(path: &str) -> Option<String> {
    (!path.is_empty() && !path.contains('"')).then(|| format!("/select,\"{path}\""))
}

impl App {
    /// Open the list with the window, if it was open the last time.
    pub fn start_files(&mut self) {
        let app = self.proxy.clone();
        let answer = move |listing| drop(app.send_event(Message::Files(listing)));
        self.files = self.settings.files.then(|| Files::open(answer));
    }

    pub fn show_files(&mut self, files: bool) {
        self.settings.files = files;
        self.start_files();
        self.follow_shell();
        self.change(Settings { files, ..self.settings.clone() });
    }

    /// Show the folder that the focused pane is in now, as it is now.
    pub fn follow_shell(&mut self) {
        // The files of a virtual machine can be read once it is on.
        let on = |s: &&Session| !s.shell.is_machine() || s.prompted();
        let Some((shell, folder)) = self.focused().filter(on).map(|s| (s.shell, s.folder())) else { return };
        if let Some(files) = &mut self.files {
            files.follow(shell, &folder);
            self.repaint_bar();
        }
    }

    pub fn on_files(&mut self, what: Do) {
        let Some(files) = &mut self.files else { return };
        let Some(shell) = files.of.as_ref().map(|(shell, _)| *shell) else { return };
        if what != Do::Edit {
            files.typing = None;
        }
        match what {
            Do::Choose(path) => files.chosen = Some(path),
            Do::Fold(path) => files.fold(path),
            Do::Root(path) => files.choose(&path),
            Do::Up => {
                let up = paths::parent(&files.root).to_string();
                files.choose(&up);
            }
            Do::Refresh => files.refresh(),
            Do::Follow => files.rejoin(),
            Do::Edit => files.typing = Some(files.root.clone()),
            Do::Copy(path) => set_clipboard(path),
            Do::Insert(path) => {
                self.send(|s| keys::paste(&(paths::typed(&path, s.shell, &s.drive) + " "), s.shell, s.mode()))
            }
            Do::Enter(path) => {
                if let Some(session) = self.focused_mut().filter(|s| !s.busy()) {
                    session.follow();
                    let to_drive = if shell.is_cmd() { "/d " } else { "" };
                    let path = paths::typed(&path, shell, &session.drive);
                    session.write(format!("cd {to_drive}{path}\r").into_bytes());
                }
            }
            Do::Tab(path) => drop(self.open(shell, &path)),
            Do::Reveal(path) => reveal(path, shell),
        }
        self.repaint_bar();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{Receiver, channel};
    use std::time::Duration;

    use super::*;

    struct Rig {
        files: Files,
        answers: Receiver<Listing>,
    }

    impl Rig {
        fn new() -> Self {
            let (send, answers) = channel();
            Self { files: Files::open(move |listing| send.send(listing).unwrap()), answers }
        }

        fn answer(&mut self) {
            let listing = self.answers.recv_timeout(Duration::from_secs(20)).expect("an answer");
            self.files.answer(listing);
        }

        fn names(&self) -> Vec<String> {
            self.files.rows.iter().map(|row| "  ".repeat(row.depth) + &row.name).collect()
        }
    }

    /// Makes a folder in WSL, and returns its path.
    fn folder() -> String {
        let make =
            r"d=$(mktemp -d) && cd $d && mkdir -p b/inner '中文 x' && touch b/one Z a && ln -s b link && printf %s $d";
        String::from_utf8(shell::in_wsl(make).output().unwrap().stdout).unwrap()
    }

    #[test]
    fn folders_come_first_and_links_to_folders_can_be_unfolded() {
        let (mut rig, folder) = (Rig::new(), folder());
        rig.files.follow(WSL, &folder);
        rig.answer();
        assert_eq!(rig.names(), ["b", "link", "中文 x", "a", "Z"]);
        rig.files.fold(format!("{folder}/link"));
        rig.answer();
        assert_eq!(rig.names(), ["b", "link", "  inner", "  one", "中文 x", "a", "Z"]);
        rig.files.fold(format!("{folder}/link"));
        assert_eq!(rig.names().len(), 5);
        shell::in_wsl(&format!("rm -r {folder}")).status().unwrap();
        rig.files.refresh();
        rig.answer();
        assert!(rig.files.missing && rig.files.rows.is_empty());
    }

    #[test]
    fn the_list_follows_the_shell_until_the_user_goes_elsewhere() {
        let mut rig = Rig::new();
        rig.files.follow(WSL, "");
        rig.answer();
        assert!(rig.files.root.starts_with('/'), "the home folder");
        rig.files.follow(WSL, "/usr");
        rig.answer();
        assert_eq!(rig.files.root, "/usr");
        assert!(rig.names().contains(&"bin".into()));

        rig.files.choose("/etc");
        rig.answer();
        rig.files.follow(WSL, "/tmp");
        rig.answer();
        assert_eq!((rig.files.root.as_str(), rig.files.apart), ("/etc", true));
        rig.files.rejoin();
        rig.answer();
        assert_eq!((rig.files.root.as_str(), rig.files.apart), ("/tmp", false));
        rig.files.choose("/no such folder");
        rig.answer();
        assert!(rig.files.missing);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_virtual_machine_has_files_of_its_own_while_it_is_on() {
        // Instead of vm.exe, one machine is on and is this computer, with a find that knows as little as that of Alpine.
        let (mut rig, folder) = (Rig::new(), folder());
        let make = format!(
            r#"echo '#!/bin/sh
[ "$1 $2 $3" = "--json run dev" ] || exit 1; shift 3; PATH={folder}/b:$PATH exec "$@"' >{folder}/vm
echo '#!/bin/sh
case "$*" in *-printf* | *\(*) exit 1; esac; exec /usr/bin/find "$@"' >{folder}/b/find
chmod +x {folder}/vm {folder}/b/find"#
        );
        shell::in_wsl(&make).status().unwrap();
        vms::use_program(&Settings { vm_program: format!("{folder}/vm"), ..Settings::default() });

        rig.files.follow(WSL, &folder);
        rig.answer();
        rig.files.fold(format!("{folder}/b"));
        rig.answer();
        assert!(rig.names().contains(&"  one".into()));
        rig.files.follow(Shell::machine("dev"), &folder);
        rig.answer();
        assert_eq!(
            rig.names(),
            ["b", "link", "中文 x", "a", "vm", "Z"],
            "the folder of WSL was unfolded, not this one"
        );
        rig.files.follow(Shell::machine("off"), &folder);
        rig.answer();
        assert!(rig.files.missing);
        rig.files.follow(Shell::machine("dev"), &folder);
        rig.answer();
        assert!(!rig.files.missing && rig.names().len() == 6);
        shell::in_wsl(&format!("rm -r {folder}")).status().unwrap();
    }

    #[test]
    fn explorer_gets_one_path_or_none() {
        assert_eq!(show(r"C:\a b,c").as_deref(), Some(r#"/select,"C:\a b,c""#));
        assert_eq!([show(""), show(r#"C:\a" /root,"\\host\s"#)], [None, None]);
    }

    /// Windows signs in to the computer that a link leads to, for each link in a folder that is only looked at.
    #[cfg(windows)]
    #[test]
    fn regression_fb20261231a_no_link_is_followed_to_list_a_folder() {
        use std::os::windows::fs::{symlink_dir, symlink_file};
        let folder = std::env::temp_dir().join(format!("vditerm-links-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("sub")).unwrap();
        let share = |of: &str| symlink_dir(r"\\127.0.0.1\c$\Windows", folder.join(of));
        if share("share").is_err() {
            std::fs::remove_dir_all(folder).unwrap();
            return eprintln!("NOT TESTED: no right to make links");
        }
        symlink_dir(folder.join("sub"), folder.join("near")).unwrap();
        symlink_dir("sub", folder.join("beside")).unwrap();
        symlink_dir(r"C:\no such folder", folder.join("away")).unwrap();
        symlink_file(folder.join("sub"), folder.join("file")).unwrap();
        let mut entries = list(&folder.to_string_lossy()).unwrap().1;
        entries.sort_by_key(|entry| entry.name.clone());
        let entries: Vec<_> = entries.iter().map(|entry| (entry.name.as_str(), entry.folder)).collect();
        std::fs::remove_dir_all(&folder).unwrap();
        let expected =
            [("away", true), ("beside", true), ("file", false), ("near", true), ("share", false), ("sub", true)];
        assert_eq!(entries, expected);
    }

    #[test]
    fn folders_of_windows_are_read_without_wsl() {
        let folder = std::env::temp_dir().join(format!("vditerm-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("sub")).unwrap();
        std::fs::write(folder.join("file"), "").unwrap();
        let (path, mut entries) = list(&folder.to_string_lossy()).unwrap();
        entries.sort_by_key(|entry| entry.name.clone());
        let entry = |name: &str, folder| Entry { name: name.into(), folder };
        assert_eq!(
            (path.as_str(), entries),
            (&*folder.to_string_lossy(), vec![entry("file", false), entry("sub", true)])
        );
        std::fs::remove_dir_all(folder).unwrap();
        assert!(list("~").is_some() && list("").is_some() && list("/no such folder").is_none());
    }
}

//! Where the shells of Windows are, and the programs that the user chose as one.

use std::path::{Path, PathBuf};

use crate::App;
use crate::save;
use crate::session::Message;
use crate::settings::Settings;
use crate::shell::{GIT_BASH, OTHERS, POWERSHELL_7, SHELLS, Shell, WSL};

/// Folders that programs are installed in without being in PATH, each below the one in a variable.
const PLACES: [(Shell, &str, &str); 4] = [
    (POWERSHELL_7, "ProgramFiles", r"PowerShell\7"),
    (GIT_BASH, "ProgramFiles", "Git"),
    (GIT_BASH, "LOCALAPPDATA", r"Programs\Git"),
    (GIT_BASH, "USERPROFILE", r"scoop\apps\git\current"),
];

/// Where the program of a shell is. Starts nothing to find out.
pub fn find(shell: Shell) -> Option<PathBuf> {
    let places = PLACES.iter().filter(|(of, ..)| *of == shell);
    let places = places.filter_map(|(_, base, folder)| Some(Path::new(&std::env::var_os(base)?).join(folder)));
    let path = std::env::var_os("PATH").unwrap_or_default();
    find_in(places.chain(std::env::split_paths(&path)), shell)
}

fn find_in(folders: impl Iterator<Item = PathBuf>, shell: Shell) -> Option<PathBuf> {
    let around = |folder: PathBuf| {
        // Of Git, PATH only has the folder of git.exe, which is one further in.
        let outer = folder.parent().filter(|_| shell == GIT_BASH).map(PathBuf::from);
        [Some(folder), outer].into_iter().flatten()
    };
    let folders = folders.filter(|folder| folder.is_absolute()).flat_map(around);
    folders.map(|folder| folder.join(shell.program)).find(|program| program.exists())
}

/// The shell for a program that the user chose. `chosen` are the ones from before.
fn recognize(path: &Path, chosen: &[Shell]) -> Shell {
    let named = |name: &str| path.file_name().is_some_and(|own| own.eq_ignore_ascii_case(name));
    if named(WSL.program) || named("bash.exe") && path.with_file_name(WSL.program).exists() {
        return WSL;
    }
    // Git has it in bin and in usr\bin.
    let git = path.ancestors().skip(2).take(2).map(|folder| folder.join(GIT_BASH.program));
    let git = git.filter(|_| named("bash.exe")).find(|program| program.exists());
    let path = git.as_deref().unwrap_or(path);
    let found = |shell: &Shell| find(*shell).is_some_and(|program| program.as_os_str().eq_ignore_ascii_case(path));
    if let Some(shell) = SHELLS.into_iter().chain(OTHERS).chain(chosen.iter().copied()).find(found) {
        return shell;
    }
    let text = |part: Option<&std::ffi::OsStr>| part.unwrap_or_default().to_string_lossy().into_owned();
    let (name, folder) = (text(path.file_stem()), text(path.parent().and_then(Path::file_name)));
    let path = path.to_string_lossy();
    let taken = |name: &String| SHELLS.iter().chain(&OTHERS).chain(chosen).any(|shell| shell.name == name);
    let longer = format!("{name}（{folder}）");
    let name = [name, longer].into_iter().find(|name| !taken(name)).unwrap_or(path.clone().into());
    Shell::chosen(&name, &path)
}

impl App {
    /// See which shells are there now. On a thread, because a folder in PATH can be slow.
    pub fn find_shells(&self) {
        let app = self.proxy.clone();
        std::thread::spawn(move || {
            let shells = OTHERS.into_iter().filter(|shell| find(*shell).is_some()).collect();
            let _ = app.send_event(Message::Shells(shells));
        });
    }

    pub fn choose_shell(&self) {
        let Some(gui) = &self.gui else { return };
        let (app, chosen) = (self.proxy.clone(), self.settings.programs.clone());
        save::choose(&gui.window, "選擇當作 shell 的程式", "程式\0*.exe\0", move |path| {
            let _ = app.send_event(Message::Chosen(recognize(&path, &chosen)));
        });
    }

    pub fn use_shell(&mut self, shell: Shell) {
        let mut settings = Settings { shell, ..self.settings.clone() };
        if shell.is_chosen() && !settings.programs.contains(&shell) {
            settings.programs.push(shell);
        }
        self.change(settings);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Makes empty files in a folder of its own, and returns that.
    fn with_files(name: &str, files: &[&str]) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("vditerm-{name}-{}", std::process::id()));
        for file in files.iter().map(|file| folder.join(file)) {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "").unwrap();
        }
        folder
    }

    #[test]
    fn git_bash_is_found_by_git_and_not_by_the_bash_of_wsl() {
        let folder = with_files("find", &["System32/bash.exe", "Git/git-bash.exe", "Git/cmd/git.exe", "7/pwsh.exe"]);
        let find = |shell, inside: &[&str]| find_in(inside.iter().map(|name| folder.join(name)), shell);
        assert_eq!(find(GIT_BASH, &["System32", "7"]), None);
        assert_eq!(find(GIT_BASH, &["System32", "Git/cmd"]), Some(folder.join("Git").join("git-bash.exe")));
        assert_eq!(find(POWERSHELL_7, &["Git/cmd"]), None);
        assert_eq!(find(POWERSHELL_7, &["no such folder", "7"]), Some(folder.join("7").join("pwsh.exe")));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_program_that_is_known_is_not_a_new_one() {
        let files = ["wsl/bash.exe", "wsl/wsl.exe", "Git/git-bash.exe", "Git/bin/bash.exe", "Git/usr/bin/bash.exe"];
        let folder = with_files("known", &files);
        assert_eq!([0, 1].map(|i| recognize(&folder.join(files[i]), &[])), [WSL, WSL]);
        for file in &files[2..] {
            let git = recognize(&folder.join(file), &[]);
            assert_eq!((git.name, Path::new(git.program)), ("git-bash", &*folder.join("Git").join("git-bash.exe")));
            assert!(git.is_git_bash() && recognize(&folder.join(file), &[git]) == git, "{file}");
        }
        std::fs::remove_dir_all(folder).unwrap();
        #[cfg(windows)]
        for shell in [WSL, crate::shell::POWERSHELL, crate::shell::CMD] {
            let path = find(shell).unwrap().to_string_lossy().to_uppercase();
            assert_eq!(recognize(Path::new(&path), &[]), shell);
        }
    }

    #[test]
    fn programs_with_the_same_name_can_be_told_apart() {
        let folder = with_files("names", &["a/nu.exe", "b/nu.exe", "c/b/nu.exe", "WSL/PowerShell.exe"]);
        let mut chosen = Vec::new();
        for (file, name) in [("a", "nu"), ("b", "nu（b）"), ("a", "nu"), ("WSL", "PowerShell（WSL）")] {
            let file = folder.join(file).join(if file == "WSL" { "PowerShell.exe" } else { "nu.exe" });
            let shell = recognize(&file, &chosen);
            assert_eq!((shell.name, Path::new(shell.program)), (name, &*file));
            chosen.push(shell);
        }
        let last = recognize(&folder.join("c/b/nu.exe"), &chosen);
        assert_eq!(last.name, last.program, "there is no shorter name");
        std::fs::remove_dir_all(folder).unwrap();
    }
}

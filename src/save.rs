//! Files that the user chooses, in a window of Windows.

use std::path::PathBuf;
use std::rc::Rc;

use winit::window::Window;

/// Ask where to keep text, in a window of its own, so that the terminal goes on.
pub fn ask(window: &Rc<Window>, name: &str, text: String) {
    let kinds = "文字檔\0*.txt\0所有檔案\0*.*\0";
    show(window, Dialog { name: file_name(name), title: "另存捲動紀錄", kinds, new: true }, move |path| {
        if let Err(e) = std::fs::write(path, text) {
            crate::alert(&format!("無法另存捲動紀錄：{e}"));
        }
    });
}

/// Let the user choose a file that is there. `kinds` has the name and the pattern of each kind, all ended by a NUL.
pub fn choose(
    window: &Rc<Window>,
    title: &'static str,
    kinds: &'static str,
    then: impl FnOnce(PathBuf) + Send + 'static,
) {
    show(window, Dialog { name: String::new(), title, kinds, new: false }, then);
}

struct Dialog {
    name: String,
    title: &'static str,
    kinds: &'static str,
    /// Whether the file is to be written.
    new: bool,
}

#[cfg_attr(not(windows), allow(unused_variables))]
fn show(window: &Rc<Window>, dialog: Dialog, then: impl FnOnce(PathBuf) + Send + 'static) {
    #[cfg(windows)]
    {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|handle| handle.as_raw()) else { return };
        let owner = handle.hwnd.get();
        std::thread::spawn(move || dialog.run(owner).map(then));
    }
    #[cfg(not(windows))]
    let Dialog { name, title, kinds, new } = dialog;
}

/// The name of a file without the characters that Windows does not accept.
fn file_name(title: &str) -> String {
    let allowed = |c: &char| !r#"<>:"/\|?*"#.contains(*c) && !c.is_control();
    let name: String = title.chars().filter(allowed).take(80).collect();
    let name = name.trim_matches([' ', '.']);
    format!("{}.txt", if name.is_empty() { "VDITerm" } else { name })
}

#[cfg(windows)]
impl Dialog {
    /// None if the user does not want to.
    fn run(self, owner: isize) -> Option<PathBuf> {
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::UI::Controls::Dialogs::{
            GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR,
            OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
        };
        let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<_>>();
        let (kinds, kind, title) = (wide(self.kinds), wide("txt"), wide(self.title));
        let mut path = wide(&self.name);
        path.resize(4096, 0);
        let must = if self.new { OFN_OVERWRITEPROMPT } else { OFN_FILEMUSTEXIST };
        let mut request = OPENFILENAMEW {
            lStructSize: size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: owner as _,
            lpstrFilter: kinds.as_ptr(),
            lpstrFile: path.as_mut_ptr(),
            nMaxFile: path.len() as u32,
            lpstrTitle: title.as_ptr(),
            lpstrDefExt: if self.new { kind.as_ptr() } else { std::ptr::null() },
            Flags: OFN_HIDEREADONLY | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | must,
            ..Default::default()
        };
        let show = if self.new { GetSaveFileNameW } else { GetOpenFileNameW };
        if unsafe { show(&mut request) } == 0 {
            return None;
        }
        let length = path.iter().position(|&c| c == 0)?;
        Some(std::ffi::OsString::from_wide(&path[..length]).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_becomes_a_name_that_windows_accepts() {
        assert_eq!(file_name("me@pc: ~/git"), "me@pc ~git.txt");
        assert_eq!(file_name(" ../?.. "), "VDITerm.txt");
    }
}

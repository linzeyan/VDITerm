//! Keep text in a file that the user chooses.

use std::rc::Rc;

use winit::window::Window;

/// Ask where, in a window of its own, so that the terminal goes on.
pub fn ask(window: &Rc<Window>, name: &str, text: String) {
    let name = file_name(name);
    #[cfg(windows)]
    {
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let Ok(RawWindowHandle::Win32(handle)) = window.window_handle().map(|handle| handle.as_raw()) else { return };
        let owner = handle.hwnd.get();
        std::thread::spawn(move || {
            let written = dialog(owner, &name).map(|path| std::fs::write(path, text));
            if let Some(Err(e)) = written {
                crate::alert(&format!("無法另存捲動紀錄：{e}"));
            }
        });
    }
    #[cfg(not(windows))]
    let _ = (window, name, text);
}

/// The name of a file without the characters that Windows does not accept.
fn file_name(title: &str) -> String {
    let allowed = |c: &char| !r#"<>:"/\|?*"#.contains(*c) && !c.is_control();
    let name: String = title.chars().filter(allowed).take(80).collect();
    let name = name.trim_matches([' ', '.']);
    format!("{}.txt", if name.is_empty() { "VDITerm" } else { name })
}

/// None if the user does not want to.
#[cfg(windows)]
fn dialog(owner: isize, name: &str) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetSaveFileNameW, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<_>>();
    let (kinds, kind, title) = (wide("文字檔\0*.txt\0所有檔案\0*.*\0"), wide("txt"), wide("另存捲動紀錄"));
    let mut path = wide(name);
    path.resize(4096, 0);
    let mut request = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner as _,
        lpstrFilter: kinds.as_ptr(),
        lpstrFile: path.as_mut_ptr(),
        nMaxFile: path.len() as u32,
        lpstrTitle: title.as_ptr(),
        lpstrDefExt: kind.as_ptr(),
        Flags: OFN_HIDEREADONLY | OFN_NOCHANGEDIR | OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST,
        ..Default::default()
    };
    if unsafe { GetSaveFileNameW(&mut request) } == 0 {
        return None;
    }
    let length = path.iter().position(|&c| c == 0)?;
    Some(std::ffi::OsString::from_wide(&path[..length]).into())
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

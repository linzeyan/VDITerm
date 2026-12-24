//! Icons of the programs on this computer.

/// The icon of a program in PATH: `size` × `size` pixels of red, green, blue and opacity,
/// the colours already multiplied by the opacity.
#[cfg(windows)]
pub fn icon(program: &str, size: usize) -> Option<Vec<[u8; 4]>> {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null_mut;

    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{DI_NORMAL, DestroyIcon, DrawIconEx, PrivateExtractIconsW};

    let folders = std::env::var_os("PATH")?;
    let path = std::env::split_paths(&folders).map(|folder| folder.join(program)).find(|path| path.exists())?;
    let mut wide = [0u16; 260];
    let last = wide.len() - 1;
    wide[..last].iter_mut().zip(path.as_os_str().encode_wide()).for_each(|(to, from)| *to = from);

    let side = size as i32;
    let header = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: side,
        biHeight: -side,
        biPlanes: 1,
        biBitCount: 32,
        ..Default::default()
    };
    let info = BITMAPINFO { bmiHeader: header, ..Default::default() };
    unsafe {
        let mut icon = null_mut();
        if PrivateExtractIconsW(wide.as_ptr(), 0, side, side, &mut icon, null_mut(), 1, 0) != 1 || icon.is_null() {
            return None;
        }
        let dc = CreateCompatibleDC(null_mut());
        let mut bits = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        let pixels = (!bitmap.is_null()).then(|| {
            let before = SelectObject(dc, bitmap);
            DrawIconEx(dc, 0, 0, icon, side, side, 0, null_mut(), DI_NORMAL);
            GdiFlush();
            let pixels = std::slice::from_raw_parts(bits as *const [u8; 4], size * size);
            let pixels = pixels.iter().map(|&[b, g, r, a]| [r, g, b, a]).collect();
            SelectObject(dc, before);
            DeleteObject(bitmap);
            pixels
        });
        DeleteDC(dc);
        DestroyIcon(icon);
        pixels
    }
}

#[cfg(not(windows))]
pub fn icon(_: &str, _: usize) -> Option<Vec<[u8; 4]>> {
    None
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::shell::SHELLS;

    #[test]
    fn every_shell_has_an_icon_with_a_transparent_edge() {
        for shell in SHELLS {
            let icon = icon(shell.program, 16).expect(shell.name);
            let solid = icon.iter().filter(|pixel| pixel[3] > 200).count();
            assert!((40..256).contains(&solid), "{}: {solid} solid pixels", shell.name);
        }
        assert!(icon("no-such-program.exe", 16).is_none());
    }
}

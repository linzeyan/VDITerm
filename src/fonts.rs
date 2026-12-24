//! Fonts installed on this computer.

use std::sync::Arc;

/// How much of a file shows which font it is.
const START: usize = 4096;

#[derive(Clone)]
pub struct Font {
    data: Arc<dyn AsRef<[u8]> + Send + Sync>,
    /// Where this font starts in `data`, which can hold several.
    pub offset: u32,
    /// How bold it is, from 100 to 900, for files that hold every weight.
    pub weight: f32,
}

impl Font {
    pub fn data(&self) -> &[u8] {
        (*self.data).as_ref()
    }

    pub fn shared(&self) -> Arc<dyn AsRef<[u8]> + Send + Sync> {
        self.data.clone()
    }

    /// Whether both are in the same file. It starts with checksums of everything in it.
    pub fn same_file(&self, other: &Self) -> bool {
        let start = |font: &Self| (font.data().len(), font.data()[..START.min(font.data().len())].to_vec());
        start(self) == start(other)
    }

    /// Its number in `data`.
    pub fn index(&self) -> u32 {
        let starts = if self.data().starts_with(b"ttcf") { self.data()[12..].as_chunks().0 } else { &[] };
        starts.iter().position(|&start| u32::from_be_bytes(start) == self.offset).unwrap_or(0) as u32
    }
}

pub fn default_family() -> String {
    let wanted = ["Cascadia Mono TC", "Cascadia Mono", "Consolas"];
    wanted.into_iter().find(|name| exists(name)).unwrap_or("Courier New").into()
}

#[cfg(windows)]
pub use windows::{exists, families, open};

#[cfg(windows)]
mod windows {
    use std::collections::BTreeSet;
    use std::fs::File;
    use std::path::Path;
    use std::ptr::null_mut;

    use memmap2::Mmap;
    use windows_sys::Win32::Foundation::LPARAM;
    use windows_sys::Win32::Graphics::Gdi::*;

    use super::*;

    const FAILED: u32 = GDI_ERROR as u32;
    const FILE: u32 = 0;
    const COLLECTION: u32 = u32::from_le_bytes(*b"ttcf");

    fn request(family: &str, weight: i32) -> LOGFONTW {
        let mut font = LOGFONTW { lfHeight: -100, lfWeight: weight, lfCharSet: DEFAULT_CHARSET, ..Default::default() };
        let last = font.lfFaceName.len() - 1;
        font.lfFaceName[..last].iter_mut().zip(family.encode_utf16()).for_each(|(to, from)| *to = from);
        font
    }

    unsafe extern "system" fn add(font: *const LOGFONTW, _: *const TEXTMETRICW, kind: u32, found: LPARAM) -> i32 {
        let (font, found) = unsafe { (&*font, &mut *(found as *mut BTreeSet<String>)) };
        let name = String::from_utf16_lossy(font.lfFaceName.split(|&c| c == 0).next().unwrap_or_default());
        // The names with @ are for vertical text.
        if kind == TRUETYPE_FONTTYPE && font.lfPitchAndFamily & 3 == FIXED_PITCH && !name.starts_with('@') {
            found.insert(name);
        }
        1
    }

    /// Every fixed-width font, by name.
    pub fn families() -> Vec<String> {
        let mut found = BTreeSet::new();
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            EnumFontFamiliesExW(dc, &request("", 0), Some(add), &raw mut found as LPARAM, 0);
            DeleteDC(dc);
        }
        found.into_iter().collect()
    }

    unsafe extern "system" fn weigh(font: *const LOGFONTW, _: *const TEXTMETRICW, _: u32, found: LPARAM) -> i32 {
        let (font, found) = unsafe { (&*font, &mut *(found as *mut Vec<i32>)) };
        if font.lfItalic == 0 {
            found.push(font.lfWeight);
        }
        1
    }

    /// How bold the upright fonts of a family are. Empty if it is not installed.
    fn weights(family: &str) -> Vec<i32> {
        let mut found = Vec::new();
        if !family.is_empty() {
            unsafe {
                let dc = CreateCompatibleDC(null_mut());
                EnumFontFamiliesExW(dc, &request(family, 0), Some(weigh), &raw mut found as LPARAM, 0);
                DeleteDC(dc);
            }
        }
        found
    }

    pub fn exists(family: &str) -> bool {
        !weights(family).is_empty()
    }

    /// The file with a font, to use it in place: a copy would take as much memory as the file is long.
    fn installed(start: &[u8], size: u32) -> Option<Mmap> {
        let folders = [("WINDIR", "Fonts"), ("LOCALAPPDATA", "Microsoft\\Windows\\Fonts")];
        let folders = folders.iter().filter_map(|(base, rest)| Some(Path::new(&std::env::var_os(base)?).join(rest)));
        let files = folders.filter_map(|folder| folder.read_dir().ok()).flatten().flatten();
        files.filter(|file| file.metadata().is_ok_and(|about| about.len() == size as u64)).find_map(|file| {
            // SAFETY: Windows does not let a program make a file shorter while it is used like this.
            let file = unsafe { Mmap::map(&File::open(file.path()).ok()?) }.ok()?;
            file.starts_with(start).then_some(file)
        })
    }

    pub fn open(family: &str, bold: bool) -> Option<Font> {
        // Windows would quietly open another font, or another weight, instead.
        let weights = weights(family);
        let regular = weights.iter().copied().min_by_key(|weight| (weight - 400).abs())?;
        let weight = if bold { weights.iter().copied().max()?.max(700) } else { regular };
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            let font = CreateFontIndirectW(&request(family, weight));
            let before = SelectObject(dc, font);
            let size = |table| Some(GetFontData(dc, table, 0, null_mut(), 0)).filter(|&size| size != FAILED);
            let (table, whole) = size(COLLECTION).map_or((FILE, size(FILE)), |size| (COLLECTION, Some(size)));
            let opened = whole.zip(size(FILE)).and_then(|(whole, rest)| {
                let read = |size: u32| {
                    let mut data = vec![0u8; size as usize];
                    (GetFontData(dc, table, 0, data.as_mut_ptr().cast(), size) == size).then_some(data)
                };
                let data: Arc<dyn AsRef<[u8]> + Send + Sync> = match installed(&read(whole.min(START as u32))?, whole) {
                    Some(file) => Arc::new(file),
                    None => Arc::new(read(whole)?),
                };
                // For one font of a collection, Windows counts from where it starts to the end of the file.
                Some(Font { data, offset: whole - rest, weight: weight as f32 })
            });
            SelectObject(dc, before);
            DeleteObject(font);
            DeleteDC(dc);
            opened
        }
    }
}

/// Only for running the tests on Linux.
#[cfg(not(windows))]
mod linux {
    use super::*;

    pub fn families() -> Vec<String> {
        vec![default_family()]
    }

    pub fn exists(family: &str) -> bool {
        family == "Consolas"
    }

    pub fn open(family: &str, _: bool) -> Option<Font> {
        let data =
            std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf").ok().filter(|_| exists(family))?;
        Some(Font { data: Arc::new(data), offset: 0, weight: 400.0 })
    }
}

#[cfg(not(windows))]
pub use linux::{exists, families, open};

#[cfg(test)]
mod tests {
    use super::*;
    use swash::FontRef;

    #[test]
    fn every_listed_font_can_be_opened() {
        let families = families();
        println!("{families:#?}");
        assert!(families.contains(&default_family()));
        for family in families {
            let font = open(&family, false).expect(&family);
            assert_eq!(FontRef::from_index(font.data(), font.index() as usize).expect(&family).offset, font.offset);
            let font = FontRef::from_offset(font.data(), font.offset).expect(&family);
            assert_ne!(font.charmap().map('M'), 0, "{family} has no letters");
        }
    }

    #[test]
    fn a_font_that_is_not_installed_is_not_replaced_by_another() {
        assert!(!exists("") && !exists("No Such Font"));
        assert!(open("No Such Font", false).is_none());
    }
}

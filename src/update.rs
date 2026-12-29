//! Newer versions, from the releases on GitHub.

use std::fs::{self, File};
use std::io::{self, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use zip::ZipArchive;
use zip::result::ZipResult;

use crate::App;
use crate::session::Message;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// A program in our folder, and where its releases are. That can be changed when building, to try it without GitHub.
#[derive(Clone, Copy)]
struct Product {
    program: &'static str,
    /// What its files in a release start with.
    name: &'static str,
    releases: &'static str,
}

const VDITERM: Product = Product {
    program: "VDITerm.exe",
    name: "vditerm",
    releases: match option_env!("VDITERM_RELEASES") {
        Some(releases) => releases,
        None => "https://github.com/linzeyan/VDITerm/releases",
    },
};
/// Only for the first time. It updates itself after that.
const VM: Product = Product {
    program: "vm.exe",
    name: "vm",
    releases: match option_env!("VM_RELEASES") {
        Some(releases) => releases,
        None => "https://github.com/linzeyan/vm/releases",
    },
};
/// The window comes first.
const FIRST: Duration = Duration::from_secs(10);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    #[default]
    Unknown,
    Working(&'static str),
    Newest,
    /// This version can be installed.
    Found(String),
    /// This version is used from the next start on.
    Installed(String),
    Failed(String),
}

impl State {
    pub fn text(&self) -> String {
        match self {
            State::Unknown => String::new(),
            State::Working(what) => (*what).into(),
            State::Newest => "已經是最新版。".into(),
            State::Found(version) => format!("有新版 {version}。"),
            State::Installed(version) => format!("{version} 裝好了，重新啟動後使用。"),
            State::Failed(why) => format!("更新失敗：{why}"),
        }
    }
}

impl App {
    /// Ask to look for a newer version now and then.
    pub fn start_updates(&self) {
        let app = self.proxy.clone();
        thread::spawn(move || {
            thread::sleep(FIRST);
            if let Some(folder) = folder() {
                tidy(&folder);
            }
            while app.send_event(Message::Due).is_ok() {
                thread::sleep(DAY);
            }
        });
    }

    /// Look for a newer version, and install it if the user wants that.
    pub fn update(&mut self) {
        let found = matches!(self.update, State::Found(_));
        if matches!(self.update, State::Working(_) | State::Installed(_)) {
            return;
        }
        let install = found || self.settings.update;
        self.update = State::Working(match (found, install) {
            (true, _) => "正在下載…",
            (_, true) => "正在檢查和下載…",
            _ => "正在檢查…",
        });
        let app = self.proxy.clone();
        thread::spawn(move || {
            let state = folder().ok_or("找不到程式的資料夾".into());
            let state = state.and_then(|folder| update(VDITERM, &folder, VERSION, install));
            let _ = app.send_event(Message::Update(state.unwrap_or_else(State::Failed)));
        });
        self.repaint_bar();
    }
}

fn folder() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.into())
}

/// Put vm.exe in our folder. Takes as long as the download.
pub fn get_vm() -> Result<(), String> {
    update(VM, &folder().ok_or("找不到程式的資料夾")?, "", true).map(drop)
}

/// Only one thread at a time changes the folder. Those of this window wait, another window has to try again.
fn lock(folder: &Path) -> Result<(File, MutexGuard<'static, ()>), String> {
    static OURS: Mutex<()> = Mutex::new(());
    let ours = OURS.lock().unwrap();
    Ok((system::lock(folder)?, ours))
}

/// Compare the newest release with the version `now` in this folder, which is empty if the program is not there. A
/// program that is running goes on as it is.
fn update(product: Product, folder: &Path, now: &str, install: bool) -> Result<State, String> {
    let Product { program, name, releases } = product;
    let _only = lock(folder)?;
    let list = system::fetch(&format!("{releases}/latest/download/latest.txt"))?;
    let (newest, sum) = parse(program, &String::from_utf8_lossy(&list)).ok_or("發行版的 latest.txt 不完整")?;
    if Some(newest) <= version(now) {
        return Ok(State::Newest);
    }
    let newest = newest.map(|part| part.to_string()).join(".");
    if !install {
        return Ok(State::Found(newest));
    }
    if !fs::read(folder.join(program)).is_ok_and(|data| system::sha256(&data) == sum) {
        let data = system::fetch(&format!("{releases}/download/v{newest}/{}", asset(name, &newest)))?;
        let data = unzip(program, &data).map_err(|e| format!("下載的 zip 打不開：{e}"))?;
        if system::sha256(&data) != sum {
            return Err(format!("下載的 {program} 和發行版不同"));
        }
        replace(program, folder, &data).map_err(|e| format!("無法寫入 {program}：{e}"))?;
    }
    Ok(State::Installed(newest))
}

/// The file of a release that has the program in it.
fn asset(name: &str, version: &str) -> String {
    format!("{name}-{version}-windows-amd64.zip")
}

fn unzip(program: &str, archive: &[u8]) -> ZipResult<Vec<u8>> {
    let mut data = Vec::new();
    ZipArchive::new(Cursor::new(archive))?.by_name(program)?.read_to_end(&mut data)?;
    Ok(data)
}

/// Windows lets a running program be renamed but not overwritten.
fn replace(program: &str, folder: &Path, data: &[u8]) -> io::Result<()> {
    let [now, new, old] =
        ["", ".new", &format!(".{}.old", std::process::id())].map(|end| folder.join(format!("{program}{end}")));
    let write = || {
        let mut written = File::create(&new)?;
        written.write_all(data)?;
        // Or it could be empty if the computer is switched off now.
        written.sync_all()?;
        drop(written);
        if now.exists() {
            rename(&now, &old)?;
        }
        rename(&new, &now).inspect_err(|_| drop(fs::rename(&old, &now)))
    };
    write().inspect_err(|_| drop(fs::remove_file(&new)))
}

/// Virus scanners hold a file for a moment.
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    for _ in 0..40 {
        if fs::rename(from, to).is_ok() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(100));
    }
    fs::rename(from, to)
}

/// Remove what earlier updates replaced. What is still running stays until the next time.
fn tidy(folder: &Path) {
    let Ok(_only) = lock(folder) else { return };
    for file in folder.read_dir().into_iter().flatten().flatten() {
        let name = file.file_name().to_string_lossy().into_owned();
        if name.ends_with(".old") && name.starts_with(VDITERM.program) {
            let _ = fs::remove_file(file.path());
        }
    }
}

/// The version and the SHA-256 of the program, from what `make package` writes.
fn parse(program: &str, text: &str) -> Option<([u32; 3], String)> {
    let (first, sums) = text.split_once('\n')?;
    let mut lines = sums.lines().filter_map(|line| line.split_once("  "));
    let (sum, _) = lines.find(|(_, name)| *name == program)?;
    Some((version(first.trim())?, sum.into()))
}

fn version(text: &str) -> Option<[u32; 3]> {
    let parts: Option<Vec<u32>> = text.split('.').map(|part| part.parse().ok()).collect();
    parts?.try_into().ok()
}

#[cfg(windows)]
mod system {
    use std::fs::{File, OpenOptions};
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::Path;
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::{ERROR_SHARING_VIOLATION, GetLastError};
    use windows_sys::Win32::Networking::WinInet::*;
    use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;

    /// Only one window at a time gets this file. Windows removes it with the window.
    pub fn lock(folder: &Path) -> Result<File, String> {
        let mut options = OpenOptions::new();
        options.write(true).create(true).share_mode(0).custom_flags(FILE_FLAG_DELETE_ON_CLOSE);
        options.open(folder.join("update.lock")).map_err(|e| match e.raw_os_error().map(|code| code as u32) {
            Some(ERROR_SHARING_VIOLATION) => "另一個視窗正在更新".into(),
            _ => format!("無法寫入資料夾：{e}"),
        })
    }

    /// With the proxy and the certificates of Windows.
    pub fn fetch(url: &str) -> Result<Vec<u8>, String> {
        let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<_>>();
        // Never what Windows kept of an earlier answer.
        let flags =
            INTERNET_FLAG_RELOAD | INTERNET_FLAG_NO_CACHE_WRITE | INTERNET_FLAG_NO_COOKIES | INTERNET_FLAG_NO_UI;
        unsafe {
            let internet = InternetOpenW(wide("VDITerm").as_ptr(), INTERNET_OPEN_TYPE_PRECONFIG, null(), null(), 0);
            let request = InternetOpenUrlW(internet, wide(url).as_ptr(), null(), 0, flags, 0);
            let answer = read(request);
            InternetCloseHandle(request);
            InternetCloseHandle(internet);
            answer
        }
    }

    unsafe fn read(request: *const std::ffi::c_void) -> Result<Vec<u8>, String> {
        let failed = || Err(format!("無法連到 GitHub（{}）", unsafe { GetLastError() }));
        let (mut status, mut length) = (0u32, size_of::<u32>() as u32);
        let what = HTTP_QUERY_STATUS_CODE | HTTP_QUERY_FLAG_NUMBER;
        if request.is_null()
            || unsafe { HttpQueryInfoW(request, what, (&raw mut status).cast(), &mut length, null_mut()) } == 0
        {
            return failed();
        }
        match status {
            200 => {}
            404 => return Err("GitHub 上找不到發行版".into()),
            status => return Err(format!("GitHub 回應 {status}")),
        }
        let (mut data, mut piece) = (Vec::new(), vec![0u8; 64 * 1024]);
        loop {
            let mut got = 0;
            if unsafe { InternetReadFile(request, piece.as_mut_ptr().cast(), piece.len() as u32, &mut got) } == 0 {
                return failed();
            }
            if got == 0 {
                return Ok(data);
            }
            data.extend_from_slice(&piece[..got as usize]);
        }
    }

    pub fn sha256(data: &[u8]) -> String {
        let (mut sum, length) = ([0u8; 32], data.len() as u32);
        let (kind, out) = (BCRYPT_SHA256_ALG_HANDLE, sum.as_mut_ptr());
        assert_eq!(unsafe { BCryptHash(kind, null(), 0, data.as_ptr(), length, out, 32) }, 0, "SHA-256");
        sum.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

/// Only for running the tests on Linux.
#[cfg(not(windows))]
mod system {
    use std::path::Path;

    pub fn lock(_: &Path) -> Result<std::fs::File, String> {
        Err("只有 Windows 版能更新".into())
    }

    pub fn fetch(_: &str) -> Result<Vec<u8>, String> {
        Err("只有 Windows 版能更新".into())
    }

    pub fn sha256(_: &[u8]) -> String {
        String::new()
    }
}

#[cfg(test)]
fn zipped(name: &str, data: &[u8]) -> Vec<u8> {
    let mut archive = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in [("LICENSE", b"GPL".as_slice()), (name, data)] {
        archive.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        archive.write_all(data).unwrap();
    }
    archive.finish().unwrap().into_inner()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_is_taken_out_of_the_zip_of_a_release() {
        let program = b"MZ program ".repeat(1000);
        let archive = zipped("vm.exe", &program);
        let unzip = |archive: &[u8]| unzip("vm.exe", archive);
        assert!(archive.len() < program.len() / 10, "it is compressed, like the real one");
        assert_eq!(unzip(&archive).unwrap(), program);
        assert!(unzip(&zipped("other.exe", &program)).is_err());
        assert!(unzip(&archive[..archive.len() / 2]).is_err(), "a download that was cut off");
        assert!(unzip(b"<html>Not Found</html>").is_err());
    }

    #[test]
    fn a_later_version_is_larger_and_nonsense_is_none() {
        assert!(version("0.10.0") > version("0.9.12") && version("1.0.0") > version("0.10.0"));
        assert_eq!(version("0.1.0"), Some([0, 1, 0]));
        for text in ["", "1.2", "1.2.3.4", "1.2.x", "v1.2.3", "1.2.-3"] {
            assert_eq!(version(text), None, "{text}");
        }
    }

    #[test]
    fn a_list_needs_the_program() {
        let parse = |text: &str| parse("VDITerm.exe", text);
        let list = "0.2.0\naa  vm.exe\nbb  VDITerm.exe\n";
        assert_eq!(parse(list), Some(([0, 2, 0], "bb".into())));
        assert_eq!(parse(&list.replace("bb", "bb  ../")), None);
        assert_eq!(parse("<!DOCTYPE html>\n<html>\n"), None);
        assert_eq!(parse(""), None);
    }
}

#[cfg(all(test, windows))]
mod windows_tests {
    use std::collections::HashMap;
    use std::fs::OpenOptions;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::os::windows::fs::OpenOptionsExt;
    use std::process::{Command, Stdio};
    use std::sync::Arc;
    use std::time::Instant;

    use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;

    use super::*;

    /// Answers like GitHub does, and keeps what it was asked for.
    #[derive(Clone, Default)]
    struct Releases(Arc<Mutex<Kept>>);

    #[derive(Default)]
    struct Kept {
        files: HashMap<String, Vec<u8>>,
        asked: Vec<String>,
    }

    impl Releases {
        fn start(&self, product: Product) -> Product {
            let server = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}", server.local_addr().unwrap());
            let releases = self.clone();
            thread::spawn(move || {
                for mut stream in server.incoming().flatten() {
                    let mut lines = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok);
                    let path = lines.next().unwrap_or_default().split(' ').nth(1).unwrap_or_default().to_string();
                    lines.find(|line| line.is_empty());
                    let mut kept = releases.0.lock().unwrap();
                    let (head, body) = match (path.as_str(), kept.files.get(&path)) {
                        ("/latest/download/latest.txt", _) => ("302 Found\r\nLocation: /list", Vec::new()),
                        (_, Some(body)) => ("200 OK\r\nCache-Control: max-age=600", body.clone()),
                        _ => ("404 Not Found\r\nContent-Type: text/html", b"<html>Not Found</html>".to_vec()),
                    };
                    kept.asked.push(path);
                    let head =
                        format!("HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                    let _ = stream.write_all(&[head.as_bytes(), &body].concat());
                }
            });
            Product { releases: url.leak(), ..product }
        }

        fn publish(&self, Product { program, name, .. }: Product, version: &str, data: &[u8]) {
            let list = format!("{version}\n{}  {program}\n", system::sha256(data));
            let mut kept = self.0.lock().unwrap();
            kept.files.insert(format!("/download/v{version}/{}", asset(name, version)), zipped(program, data));
            kept.files.insert("/list".into(), list.into());
        }

        fn asked(&self) -> Vec<String> {
            let asked = std::mem::take(&mut self.0.lock().unwrap().asked);
            asked.into_iter().filter(|path| path.starts_with("/download/")).collect()
        }
    }

    const PROGRAM: &str = VDITERM.program;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("vditerm-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(PROGRAM), "old").unwrap();
            Self(folder)
        }

        fn files(&self) -> Vec<String> {
            let mut names: Vec<_> =
                self.0.read_dir().unwrap().map(|file| file.unwrap().file_name().into_string().unwrap()).collect();
            names.sort();
            names
        }

        fn program(&self) -> Vec<u8> {
            std::fs::read(self.0.join(PROGRAM)).unwrap()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_newer_version_replaces_a_program_that_is_running() {
        let (releases, folder) = (Releases::default(), Folder::new("update"));
        let product = releases.start(VDITERM);
        let program = folder.0.join(PROGRAM);
        std::fs::copy(r"C:\Windows\System32\cmd.exe", &program).unwrap();
        let mut running = Command::new(&program).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
        let check = |install| update(product, &folder.0, "0.9.0", install);

        releases.publish(product, "0.9.0", b"other");
        assert_eq!(check(true), Ok(State::Newest));
        releases.publish(product, "0.10.0", b"new");
        assert_eq!(check(false), Ok(State::Found("0.10.0".into())), "not what it was told before");
        assert_eq!((releases.asked(), folder.files()), (vec![], vec![PROGRAM.to_string()]));

        assert_eq!(check(true), Ok(State::Installed("0.10.0".into())));
        assert_eq!(releases.asked(), ["/download/v0.10.0/vditerm-0.10.0-windows-amd64.zip"]);
        assert_eq!(folder.program(), b"new");
        assert!(running.try_wait().unwrap().is_none(), "it goes on");
        assert_eq!(check(true), Ok(State::Installed("0.10.0".into())), "from another old window");
        assert_eq!(releases.asked(), [""; 0]);

        tidy(&folder.0);
        assert_eq!(folder.files().len(), 2, "the one that is running stays");
        running.kill().unwrap();
        running.wait().unwrap();
        tidy(&folder.0);
        let begin = Instant::now();
        while folder.files() != [PROGRAM] {
            assert!(begin.elapsed() < Duration::from_secs(10), "{:?}", folder.files());
            thread::sleep(Duration::from_millis(50));
        }
    }

    #[test]
    fn a_virus_scanner_that_reads_the_program_delays_the_update() {
        let folder = Folder::new("scanned");
        let program = folder.0.join(PROGRAM);
        let scanner = OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).open(&program).unwrap();
        let scan = thread::spawn(move || {
            thread::sleep(Duration::from_millis(500));
            drop(scanner);
        });
        replace(PROGRAM, &folder.0, b"new").unwrap();
        scan.join().unwrap();
        assert_eq!(folder.program(), b"new");
    }

    #[test]
    fn nothing_changes_when_an_update_fails() {
        let (releases, folder) = (Releases::default(), Folder::new("failed"));
        let product = releases.start(VDITERM);
        let fails = |why: &str| {
            let result = update(product, &folder.0, "0.1.0", true);
            assert!(matches!(&result, Err(said) if said.contains(why)), "{result:?}");
            assert_eq!((folder.files(), folder.program()), (vec![PROGRAM.to_string()], b"old".into()));
        };
        fails("找不到發行版");
        releases.publish(product, "0.2.0", b"new");
        let program = "/download/v0.2.0/vditerm-0.2.0-windows-amd64.zip".to_string();
        releases.0.lock().unwrap().files.insert(program.clone(), zipped(PROGRAM, b"ne"));
        fails("VDITerm.exe 和發行版不同");
        releases.0.lock().unwrap().files.insert(program.clone(), b"PK".into());
        fails("zip 打不開");
        releases.0.lock().unwrap().files.remove(&program);
        fails("找不到發行版");
        let other = system::lock(&folder.0).unwrap();
        let result = update(product, &folder.0, "0.1.0", true);
        assert_eq!(result, Err("另一個視窗正在更新".into()));
        drop(other);
        let nowhere = Product { releases: "http://127.0.0.1:1", ..product };
        assert!(update(nowhere, &folder.0, "0.1.0", true).unwrap_err().contains("無法連到 GitHub"));
        let missing = folder.0.join("no such folder");
        assert!(update(product, &missing, "0.1.0", true).unwrap_err().contains("無法寫入資料夾"));
    }

    #[test]
    fn vm_is_put_next_to_ours() {
        let (releases, folder) = (Releases::default(), Folder::new("vm"));
        let vm = releases.start(VM);
        let archive = "/download/v0.1.0/vm-0.1.0-windows-amd64.zip";
        let get = || update(vm, &folder.0, "", true);
        assert!(get().unwrap_err().contains("找不到發行版"));
        releases.publish(vm, "0.1.0", b"new");
        releases.0.lock().unwrap().files.insert(archive.into(), zipped("vm.exe", b"ne"));
        assert_eq!(get(), Err("下載的 vm.exe 和發行版不同".into()));
        assert_eq!(folder.files(), [PROGRAM], "nothing broken stays there");
        // A download that was cut off by closing the window.
        std::fs::write(folder.0.join("vm.exe.new"), "n").unwrap();
        releases.publish(vm, "0.1.0", b"new");
        assert_eq!(get(), Ok(State::Installed("0.1.0".into())));
        assert_eq!(releases.asked(), [archive; 2]);
        assert_eq!((folder.files(), folder.program()), (vec![PROGRAM.into(), "vm.exe".into()], b"old".into()));
        assert_eq!(std::fs::read(folder.0.join("vm.exe")).unwrap(), b"new");
    }

    #[test]
    fn two_downloads_of_one_window_wait_for_each_other() {
        let folder = Folder::new("both");
        let [first, second] = [VDITERM, VM].map(|product| {
            let releases = Releases::default();
            let product = releases.start(product);
            releases.publish(product, "9.0.0", b"new");
            (releases, product)
        });
        // The server does not answer yet, so the first is still at it when the second begins.
        let busy = first.0.0.lock().unwrap();
        let begin = |product: Product| {
            let folder = folder.0.clone();
            let update = thread::spawn(move || update(product, &folder, "0.1.0", true));
            thread::sleep(Duration::from_millis(300));
            update
        };
        let begun = [begin(first.1), begin(second.1)];
        drop(busy);
        for update in begun {
            assert_eq!(update.join().unwrap(), Ok(State::Installed("9.0.0".into())));
        }
    }
}

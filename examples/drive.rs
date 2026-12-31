//! Types into a real VDITerm window and reports the CPU it used, as a percentage of one core.
//!
//! usage: drive.exe <VDITerm.exe> <screenshot folder> [command to start in the shell, e.g. claude [quick]]
//! "quick" tests only that command, not the plain shell or PowerShell.
//! The command "features" takes screenshots of everything else instead of measuring.
//! The commands "stress-held", "stress-repeated" and "stress-full" do each thing many times, and print what it costs and
//! what it leaves behind. "soak-60" does a bit of everything again and again for 60 minutes.
//! The commands "copying", "two-windows", "panes", "folding", "closing", "files", "saving" and "updating" check what they
//! do, and fail if it is wrong. "copying" replaces what the user has in the clipboard. "updating" needs a VDITerm.exe that was built to look
//! for releases at `RELEASES`. "machines" makes a virtual machine in a folder of its own, and deletes it. It offers the
//! vm.exe and the QEMU next to VDITerm.exe as releases at `VM_RELEASES`, and both programs have to be built to look
//! there. "old-vm" makes one with a vm.exe that is too old for that, which is a copy of this program. "shells" opens the shells of Windows that are on this computer, and programs that it chooses, which are copies
//! of this one. All of these can run at the same time, each with a VDITerm.exe in a folder of its own.
//!
//! "app" is VDITerm alone; "all" adds the Windows console host and wsl.exe it started.
//! It changes the settings and tabs, so use a copy of VDITerm.exe in its own folder, without settings.txt.
//! DRIVE_SHELL=PowerShell starts with that instead of WSL. "shells", "machines" and "old-vm" do not need WSL then.
//! The windows are on a desktop of their own, where the user does not see them and cannot close them. Expects this project in ~/git/VDITerm.

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    windows::run();
}

#[cfg(windows)]
mod windows {
    use std::arch::x86_64::_rdtsc;
    use std::cell::Cell;
    use std::mem::zeroed;
    use std::os::windows::io::AsRawHandle;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command};
    use std::ptr::{null, null_mut};
    use std::sync::{Arc, Mutex};
    use std::thread::sleep;
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::*;
    use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
    use windows_sys::Win32::Storage::Xps::PrintWindow;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
    use windows_sys::Win32::System::JobObjects::*;
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::StationsAndDesktops::{CloseDesktop, CreateDesktopW};
    use windows_sys::Win32::System::Threading::{
        AttachThreadInput, CreateProcessW, GetCurrentThreadId, GetExitCodeProcess, GetGuiResources,
        GetProcessHandleCount, GetProcessId, OpenProcess, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION,
        STARTUPINFOW, WaitForSingleObject,
    };
    use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MAPVK_VK_TO_VSC, MapVirtualKeyW, SetKeyboardState, VK_CONTROL, VK_MENU, VK_RETURN, VK_SHIFT, VkKeyScanW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    unsafe extern "system" {
        fn QueryProcessCycleTime(process: HANDLE, cycles: *mut u64) -> i32;
        fn GetStdHandle(which: u32) -> HANDLE;
        fn SetConsoleMode(console: HANDLE, mode: u32) -> i32;
    }

    unsafe extern "system" fn find(hwnd: HWND, found: LPARAM) -> i32 {
        let found = unsafe { &mut *(found as *mut (u32, HWND)) };
        let mut pid = 0;
        let mut title = [0u16; 16];
        let length = unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
            GetWindowTextW(hwnd, title.as_mut_ptr(), 16)
        };
        let named = String::from_utf16_lossy(&title[..length as usize]) == "VDITerm";
        if pid == found.0 && named && unsafe { IsWindowVisible(hwnd) } != 0 {
            found.1 = hwnd;
            return 0;
        }
        1
    }

    /// Set for the program that runs on the other desktop.
    const MOVED: &str = "VDITERM_DRIVE_MOVED";

    /// winit drops the letter if the key-up is already queued when it handles the key-down.
    const HOLD: Duration = Duration::from_millis(30);

    fn chord(hwnd: HWND, modifiers: &[u16], c: char) {
        let code = if c == '\n' { VK_RETURN } else { unsafe { VkKeyScanW(c as u16) as u16 } };
        let vk = (code & 0xff) as usize;
        let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as isize;
        // For VDITerm and this program only: the user may have Caps Lock on.
        let mut state = [0u8; 256];
        let shift = (code & 0x100 != 0).then_some(VK_SHIFT);
        modifiers.iter().copied().chain(shift).for_each(|m| state[m as usize] = 0x80);
        let (down, up, alt) = if modifiers.contains(&VK_MENU) {
            (WM_SYSKEYDOWN, WM_SYSKEYUP, 1 << 29)
        } else {
            (WM_KEYDOWN, WM_KEYUP, 0)
        };
        unsafe {
            SetKeyboardState(state.as_ptr());
            PostMessageW(hwnd, down, vk, 1 | scan << 16 | alt);
            sleep(HOLD);
            // The second one is answered after the key-down, however busy the computer is.
            SendMessageW(hwnd, WM_NULL, 0, 0);
            SendMessageW(hwnd, WM_NULL, 0, 0);
            sleep(Duration::from_millis(5));
            PostMessageW(hwnd, up, vk, 1 | scan << 16 | alt | 3 << 30);
            sleep(Duration::from_millis(5));
            SetKeyboardState([0; 256].as_ptr());
        }
    }

    fn key(hwnd: HWND, c: char) {
        chord(hwnd, &[], c);
    }

    fn line(hwnd: HWND, text: &str) {
        text.chars().chain(['\n']).for_each(|c| {
            key(hwnd, c);
            sleep(Duration::from_millis(20));
        });
    }

    /// CPU cycles used so far by VDITerm, and by everything in its job. GetProcessTimes misses work shorter than a tick.
    fn cycles(process: HANDLE, job: HANDLE) -> (u64, u64) {
        let used = |process| {
            let mut cycles = 0;
            unsafe { QueryProcessCycleTime(process, &mut cycles) };
            cycles
        };
        let all = started(job).into_iter().map(|pid| unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32);
            let cycles = used(process);
            CloseHandle(process);
            cycles
        });
        (used(process), all.sum())
    }

    /// The processes in a job that still run.
    fn started(job: HANDLE) -> Vec<usize> {
        let mut list = [0usize; 257];
        let size = size_of_val(&list) as u32;
        unsafe {
            QueryInformationJobObject(job, JobObjectBasicProcessIdList, list.as_mut_ptr() as *mut _, size, null_mut());
        }
        list[1..=(list[0] >> 32).min(256)].to_vec()
    }

    fn click(hwnd: HWND, x: isize, y: isize) {
        let at = y << 16 | x;
        unsafe {
            PostMessageW(hwnd, WM_MOUSEMOVE, 0, at);
            PostMessageW(hwnd, WM_LBUTTONDOWN, 1, at);
            PostMessageW(hwnd, WM_LBUTTONUP, 0, at);
        }
        // Clicks handled in the same frame count as one.
        sleep(Duration::from_millis(100));
    }

    fn screenshot(hwnd: HWND, path: &str) {
        if unsafe { IsIconic(hwnd) } != 0 {
            println!("the window is minimized at {path}");
        }
        let (w, h, pixels) = pixels(hwnd);
        let mut file = format!("P6 {w} {h} 255\n").into_bytes();
        file.extend(pixels.chunks(4).flat_map(|p| [p[2], p[1], p[0]]));
        std::fs::write(path, file).expect("write screenshot");
    }

    fn color(hwnd: HWND, x: isize, y: isize) -> u32 {
        let mut area: RECT = unsafe { zeroed() };
        unsafe { GetClientRect(hwnd, &mut area) };
        let (w, h, pixels) = pixels(hwnd);
        let (x, y) = (x * w as isize / area.right as isize, y * h as isize / area.bottom as isize);
        let at = (y as usize * w as usize + x as usize) * 4;
        u32::from_be_bytes([0, pixels[at + 2], pixels[at + 1], pixels[at]])
    }

    /// The width, the height, and four bytes for each pixel: blue, green, red, and one that is not used. These are the
    /// pixels of the screen. Everywhere else Windows counts for us as if its scale was 100%.
    fn pixels(hwnd: HWND) -> (i32, i32, Vec<u8>) {
        unsafe {
            let before = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let mut area: RECT = zeroed();
            GetClientRect(hwnd, &mut area);
            let (w, h) = (area.right, area.bottom);
            let screen = GetDC(hwnd);
            let dc = CreateCompatibleDC(screen);
            let bitmap = CreateCompatibleBitmap(screen, w, h);
            let old = SelectObject(dc, bitmap);
            const CLIENT_AND_FULL_CONTENT: u32 = 3;
            PrintWindow(hwnd, dc, CLIENT_AND_FULL_CONTENT);
            SelectObject(dc, old);
            let mut info: BITMAPINFO = zeroed();
            info.bmiHeader =
                BITMAPINFOHEADER { biSize: 40, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..zeroed() };
            let mut pixels = vec![0u8; (w * h * 4) as usize];
            GetDIBits(dc, bitmap, 0, h as u32, pixels.as_mut_ptr() as *mut _, &mut info, DIB_RGB_COLORS);
            DeleteObject(bitmap);
            DeleteDC(dc);
            ReleaseDC(hwnd, screen);
            SetThreadDpiAwarenessContext(before);
            (w, h, pixels)
        }
    }

    /// Wait for something that takes longer when the computer is busy. Returns whether it happened.
    fn until(mut happened: impl FnMut() -> bool) -> bool {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(12) {
            if happened() {
                return true;
            }
            sleep(Duration::from_millis(50));
        }
        false
    }

    /// Wait until this many panes have shown a prompt, which is when their folders are saved.
    fn prompts(program: &str, panes: usize) {
        let folder =
            |line: &str| line.starts_with("pane\t") && line.split('\t').nth(3).is_some_and(|it| !it.is_empty());
        if !until(|| saved_tabs(program).lines().filter(|line| folder(line)).count() == panes) {
            println!("no {panes} prompts:\n{}", saved_tabs(program));
        }
        sleep(Duration::from_millis(200));
    }

    /// Returns the job it is in, its window, and the window the user was in.
    fn start(program: &str) -> (Child, HANDLE, HWND, HWND) {
        let user_window = unsafe { GetForegroundWindow() };
        let restored = !saved_tabs(program).is_empty();
        let child = Command::new(program).spawn().expect("start VDITerm");
        let job = unsafe { CreateJobObjectW(null_mut(), null_mut()) };
        unsafe { AssignProcessToJobObject(job, child.as_raw_handle() as HANDLE) };
        let mut found: (u32, HWND) = (child.id(), null_mut());
        let start = Instant::now();
        while found.1.is_null() && start.elapsed() < Duration::from_secs(10) {
            sleep(Duration::from_millis(10));
            unsafe { EnumWindows(Some(find), &mut found as *mut _ as LPARAM) };
        }
        let hwnd = found.1;
        assert!(!hwnd.is_null(), "no window after 10 s");
        println!("window after {} ms", start.elapsed().as_millis());
        // Behind the user's windows, not off-screen: Windows discards what is drawn there.
        sleep(Duration::from_millis(200));
        unsafe {
            SetWindowPos(hwnd, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            AttachThreadInput(GetCurrentThreadId(), GetWindowThreadProcessId(hwnd, null_mut()), 1);
            SetForegroundWindow(user_window);
        }
        if restored {
            sleep(Duration::from_secs(3));
        } else {
            prompts(program, 1);
        }
        (child, job, hwnd, user_window)
    }

    fn close(mut child: Child, hwnd: HWND) {
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
        sleep(Duration::from_millis(500));
        // The answer, if it asks because a program is running.
        key(hwnd, '\n');
        sleep(Duration::from_secs(1));
        println!("closed cleanly: {}", child.try_wait().is_ok_and(|s| s.is_some_and(|s| s.success())));
        let _ = child.kill();
    }

    fn post(hwnd: HWND, message: u32, held: usize, x: isize, y: isize) {
        unsafe { PostMessageW(hwnd, message, held, y << 16 | x) };
        sleep(Duration::from_millis(16));
    }

    /// Leaves the button down.
    fn drag(hwnd: HWND, (x, y): (isize, isize), (to_x, to_y): (isize, isize)) {
        post(hwnd, WM_MOUSEMOVE, 0, x, y);
        post(hwnd, WM_LBUTTONDOWN, 1, x, y);
        (1..=10).for_each(|i| post(hwnd, WM_MOUSEMOVE, 1, x + (to_x - x) * i / 10, y + (to_y - y) * i / 10));
    }

    fn wheel(hwnd: HWND, up: i32) {
        unsafe { PostMessageW(hwnd, WM_MOUSEWHEEL, ((up * 120) << 16) as usize, 0) };
        sleep(Duration::from_millis(30));
    }

    fn with_ctrl(hwnd: HWND, work: &dyn Fn()) {
        let mut state = [0u8; 256];
        state[VK_CONTROL as usize] = 0x80;
        unsafe { SetKeyboardState(state.as_ptr()) };
        work();
        unsafe { SetKeyboardState([0; 256].as_ptr()) };
        post(hwnd, WM_MOUSEMOVE, 0, 100, 300);
    }

    /// The user keeps typing somewhere else, but this window behaves as if it had the focus.
    fn focus(hwnd: HWND) {
        unsafe {
            PostMessageW(hwnd, WM_NCACTIVATE, 1, 0);
            PostMessageW(hwnd, WM_SETFOCUS, 0, 0);
        }
    }

    struct Used {
        /// CPU cycles of VDITerm, and of everything it started too.
        cycles: (u64, u64),
        time: u64,
        memory: usize,
        /// Handles, drawing objects, window objects, threads, and processes it started.
        counts: [i64; 5],
    }

    struct Probe {
        process: HANDLE,
        job: HANDLE,
        hwnd: HWND,
        /// Clock cycles in a millisecond.
        clock: f64,
        shots: String,
    }

    impl Probe {
        fn new(child: &Child, job: HANDLE, hwnd: HWND, shots: &str) -> Self {
            let (start, clock) = (Instant::now(), unsafe { _rdtsc() });
            sleep(Duration::from_millis(200));
            let clock = (unsafe { _rdtsc() } - clock) as f64 / start.elapsed().as_secs_f64() / 1000.0;
            println!(
                "{:<34}  ms each  stall ms   during (all)    after (all)      MB before > after   left behind",
                ""
            );
            Self { process: child.as_raw_handle() as HANDLE, job, hwnd, clock, shots: shots.into() }
        }

        fn used(&self) -> Used {
            let mut memory = PROCESS_MEMORY_COUNTERS::default();
            let mut handles = 0;
            let mut threads: PROCESSENTRY32 = PROCESSENTRY32 { dwSize: 0, ..unsafe { zeroed() } };
            threads.dwSize = size_of_val(&threads) as u32;
            let (drawing, window) = unsafe {
                K32GetProcessMemoryInfo(self.process, &mut memory, size_of_val(&memory) as u32);
                GetProcessHandleCount(self.process, &mut handles);
                let (list, id) = (CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0), GetProcessId(self.process));
                let mut more = Process32First(list, &mut threads);
                while more != 0 && threads.th32ProcessID != id {
                    more = Process32Next(list, &mut threads);
                }
                CloseHandle(list);
                (GetGuiResources(self.process, 0), GetGuiResources(self.process, 1))
            };
            let started = started(self.job).len() as i64;
            Used {
                cycles: cycles(self.process, self.job),
                time: unsafe { _rdtsc() },
                memory: memory.PagefileUsage,
                counts: [handles.into(), drawing.into(), window.into(), threads.cntThreads.into(), started],
            }
        }

        /// Do something a number of times. Also shows whether it still costs something afterwards.
        fn run(&self, name: &str, times: usize, work: impl Fn(isize)) {
            let before = self.used();
            let mut stall = Duration::ZERO;
            for i in 0..times {
                work(i as isize);
                let start = Instant::now();
                unsafe { SendMessageW(self.hwnd, WM_NULL, 0, 0) };
                stall = stall.max(start.elapsed());
            }
            let worked = self.used();
            sleep(Duration::from_millis(500));
            let settled = self.used();
            sleep(Duration::from_millis(1000));
            let after = self.used();
            let percent = |from: &Used, to: &Used| {
                let share = |cycles: u64| cycles as f64 / (to.time - from.time) as f64 * 100.0;
                let all = to.cycles.1.saturating_sub(from.cycles.1);
                format!("{:6.1}% ({:5.1})", share(to.cycles.0 - from.cycles.0), share(all))
            };
            let each = (settled.cycles.0 - before.cycles.0) as f64 / self.clock / times.max(1) as f64;
            let each = if times == 0 { String::new() } else { format!("{each:.2}") };
            let during = if times == 0 { String::new() } else { percent(&before, &worked) };
            let names = ["handles", "drawing", "window", "threads", "processes"];
            let left: String = (names.iter().zip(after.counts.iter().zip(before.counts)))
                .filter(|(_, (after, before))| **after != *before)
                .map(|(name, (after, before))| format!("  {:+} {name}", after - before))
                .collect();
            println!(
                "{name:<34} {each:>8}  {:>8.0} {during:>15} {:>15}  {:7.1} > {:6.1}  {left}",
                stall.as_secs_f64() * 1000.0,
                percent(&settled, &after),
                before.memory as f64 / 1048576.0,
                after.memory as f64 / 1048576.0,
            );
            screenshot(self.hwnd, &format!("{}/{}.ppm", self.shots, name.replace([' ', ','], "-")));
        }

        fn hold(&self, name: &str) {
            self.run(name, 0, |_| {});
        }
    }

    fn stress(program: &str, shots: &str, group: &str) {
        let (mut child, job, hwnd, _) = start(program);
        focus(hwnd);
        let mut area: RECT = unsafe { zeroed() };
        unsafe { GetClientRect(hwnd, &mut area) };
        let (right, bottom) = (area.right as isize, area.bottom as isize);
        let wait = |ms| sleep(Duration::from_millis(ms));
        let point = |x: isize, y: isize| post(hwnd, WM_MOUSEMOVE, 0, x, y);
        let (ctrl_shift, alt_shift) = ([VK_CONTROL, VK_SHIFT], [VK_MENU, VK_SHIFT]);
        let p = Probe::new(&child, job, hwnd, shots);
        p.hold("one tab, nothing to do");
        match group {
            "stress-held" => {
                p.run("mouse over the text", 60, |i| point(200 + i * 8, 300));
                p.run("mouse over the tab strip", 60, |i| point(100 + i * 8, 16));
                click(hwnd, 220 + 55, 16);
                p.hold("menu open");
                p.run("mouse over the menu", 60, |i| point(320, 45 + i * 2));
                key(hwnd, '\x1b');
                p.hold("menu closed");
                chord(hwnd, &[VK_CONTROL], ',');
                p.hold("settings open");
                click(hwnd, right - 180, 632);
                p.hold("list of fonts open");
                p.run("scrolling the settings", 30, |i| wheel(hwnd, if i < 15 { -1 } else { 1 }));
                click(hwnd, right - 180, 632);
                chord(hwnd, &[VK_CONTROL], ',');
                chord(hwnd, &ctrl_shift, 'h');
                p.hold("list of hosts open");
                key(hwnd, '\x1b');
                chord(hwnd, &ctrl_shift, 'e');
                line(hwnd, "cd /usr/bin");
                p.hold("list of 1,000 files open");
                p.run("mouse over the files", 60, |i| point(100, 100 + i * 8));
                p.run("scrolling the files", 30, |i| wheel(hwnd, if i < 15 { -1 } else { 1 }));
                p.run("typing next to the files", 30, |_| {
                    key(hwnd, 'x');
                    wait(65);
                });
                chord(hwnd, &[VK_CONTROL], 'c');
                chord(hwnd, &ctrl_shift, 'e');
                p.hold("list of files closed");
                line(hwnd, "yes https://example.com/a?b=c | head -3000");
                with_ctrl(hwnd, &|| {
                    point(100, 300);
                    p.hold("Ctrl held on a link");
                    p.run("mouse with Ctrl over links", 60, |i| point(50 + i, 100 + i * 10));
                });
                chord(hwnd, &ctrl_shift, 'f');
                "exam".chars().for_each(|c| key(hwnd, c));
                p.hold("search open");
                key(hwnd, '\x1b');
                (0..2).for_each(|_| click(hwnd, 100, 16));
                p.hold("renaming a tab");
                key(hwnd, '\x1b');
                line(hwnd, "sleep 99");
                unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                p.hold("question open");
                key(hwnd, '\x1b');
                chord(hwnd, &[VK_CONTROL], 'c');
                line(hwnd, "while :;do printf '\\e]0;%s\\a' $RANDOM;sleep .1;done");
                p.hold("10 titles a second");
                chord(hwnd, &ctrl_shift, 't');
                wait(1000);
                p.hold("the same in another tab");
                chord(hwnd, &[VK_CONTROL], '1');
                chord(hwnd, &[VK_CONTROL], 'c');
                line(hwnd, "while :;do echo $RANDOM;sleep .01;done");
                p.hold("90 lines a second");
                chord(hwnd, &[VK_CONTROL], '2');
                wait(300);
                p.hold("the same in another tab");
                chord(hwnd, &[VK_CONTROL], '1');
                wait(300);
                unsafe { ShowWindow(hwnd, SW_MINIMIZE) };
                wait(300);
                p.hold("the same, minimized");
            }
            "stress-repeated" => {
                p.run("opening and closing a tab", 12, |_| {
                    chord(hwnd, &ctrl_shift, 't');
                    wait(600);
                    chord(hwnd, &ctrl_shift, 'w');
                    wait(60);
                });
                p.run("splitting and closing a pane", 12, |_| {
                    chord(hwnd, &[VK_MENU], 'd');
                    wait(600);
                    chord(hwnd, &alt_shift, 'w');
                    wait(60);
                });
                p.run("opening and closing settings", 30, |_| chord(hwnd, &[VK_CONTROL], ','));
                p.run("opening and closing the menu", 30, |_| click(hwnd, 220 + 55, 16));
                p.run("Ctrl+wheel", 40, |i| {
                    with_ctrl(hwnd, &|| wheel(hwnd, if i % 10 < 5 { 1 } else { -1 }));
                });
                p.run("Alt+K", 20, |_| chord(hwnd, &[VK_MENU], 'k'));
                p.run("searching and closing it", 20, |_| {
                    chord(hwnd, &ctrl_shift, 'f');
                    key(hwnd, 'r');
                    key(hwnd, '\x1b');
                });
                p.run("a question and Esc", 15, |i| {
                    if i == 0 {
                        line(hwnd, "sleep 99");
                    }
                    chord(hwnd, &alt_shift, 'w');
                    wait(30);
                    key(hwnd, '\x1b');
                });
                chord(hwnd, &[VK_CONTROL], 'c');
                chord(hwnd, &[VK_CONTROL], ',');
                p.run("changing the colours", 30, |i| click(hwnd, right - 98 - 164 * (i % 2), 366));
                click(hwnd, right - 180, 632);
                wait(200);
                p.run("changing the font", 30, |i| click(hwnd, right - 180, 670 + 38 * (i % 3)));
                click(hwnd, right - 180, 632);
                chord(hwnd, &[VK_CONTROL], ',');
                p.run("opening 9 tabs", 9, |_| {
                    chord(hwnd, &ctrl_shift, 't');
                    wait(250);
                });
                p.run("switching between them", 60, |i| {
                    chord(hwnd, &[VK_CONTROL], char::from(b'1' + (i % 9) as u8));
                });
                p.run("dragging a tab", 60, |i| match i {
                    0 => drag(hwnd, (100, 16), (120, 16)),
                    59 => post(hwnd, WM_LBUTTONUP, 0, 100, 16),
                    _ => post(hwnd, WM_MOUSEMOVE, 1, 120 + (i % 30) * 40, 16),
                });
                p.run("closing 9 tabs", 9, |_| {
                    chord(hwnd, &ctrl_shift, 'w');
                    wait(100);
                });
                line(hwnd, "clear;seq 100");
                // The button stays down, because letting go would replace the user's clipboard.
                drag(hwnd, (100, 300), (60, 10));
                wait(1500);
                p.hold("selecting past the top line");
                let _ = child.kill();
                return;
            }
            _ => {
                let resize = |name: &str| {
                    let size = |w, h| unsafe {
                        SetWindowPos(hwnd, HWND_BOTTOM, 0, 0, w, h, SWP_NOMOVE | SWP_NOACTIVATE);
                    };
                    p.run(name, 20, |i| {
                        size(1200 + i as i32 * 15, 720);
                        wait(16);
                    });
                };
                p.run("200,000 lines", 1, |_| {
                    line(hwnd, "seq 200000");
                    wait(2500);
                });
                p.run("typing", 30, |_| key(hwnd, 'x'));
                chord(hwnd, &[VK_CONTROL], 'c');
                p.run("dragging the scroll bar", 60, |i| match i {
                    0 => drag(hwnd, (right - 5, bottom - 10), (right - 5, bottom - 20)),
                    59 => post(hwnd, WM_LBUTTONUP, 0, right - 5, bottom - 10),
                    _ => post(hwnd, WM_MOUSEMOVE, 1, right - 5, bottom - 20 - i * 14),
                });
                p.run("wheel", 40, |i| wheel(hwnd, if i < 20 { 1 } else { -1 }));
                chord(hwnd, &ctrl_shift, 'f');
                p.run("searching for what is not there", 4, |_| key(hwnd, 'z'));
                key(hwnd, '\x1b');
                chord(hwnd, &ctrl_shift, 'f');
                p.run("searching for what is everywhere", 4, |_| key(hwnd, '1'));
                p.run("the next of the matches", 10, |_| key(hwnd, '\n'));
                key(hwnd, '\x1b');
                let settings = |name: &str| {
                    p.run(name, 6, |_| {
                        chord(hwnd, &[VK_CONTROL], ',');
                        wait(100);
                    });
                };
                settings("settings, 1 tab");
                chord(hwnd, &ctrl_shift, 't');
                wait(1000);
                settings("settings, the full tab hidden");
                p.run("200,000 lines in another tab", 1, |_| {
                    line(hwnd, "sleep 1;seq 200000");
                    chord(hwnd, &[VK_CONTROL], '1');
                    wait(3500);
                });
                settings("settings, 2 full tabs");
                p.run("Ctrl+wheel, 2 full tabs", 6, |i| {
                    with_ctrl(hwnd, &|| wheel(hwnd, if i % 2 == 0 { 1 } else { -1 }));
                    wait(100);
                });
                unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
                wait(1000);
                resize("resizing the window, 2 full tabs");
                p.run("Alt+K, 1 of 2", 1, |_| chord(hwnd, &[VK_MENU], 'k'));
                resize("resizing the window, 1 full tab");
                chord(hwnd, &[VK_CONTROL], '2');
                wait(500);
                p.run("closing the full tab", 1, |_| chord(hwnd, &ctrl_shift, 'w'));
                resize("resizing the window, none full");
            }
        }
        close(child, hwnd);
    }

    /// Every row should look like the first ones.
    fn soak(program: &str, shots: &str, minutes: u64) {
        let begin = Instant::now();
        let checks = Checks::default();
        let (child, job, hwnd, _) = start(program);
        focus(hwnd);
        let wait = |ms| sleep(Duration::from_millis(ms));
        let ctrl_shift = [VK_CONTROL, VK_SHIFT];
        let tab = |c| chord(hwnd, &[VK_CONTROL], c);
        // The size of a maximized window cannot be changed.
        click(hwnd, 1920 - 69, 16);
        line(hwnd, "while :;do echo $RANDOM;sleep .01;done");
        chord(hwnd, &ctrl_shift, '1');
        prompts(program, 2);
        line(hwnd, "top -d 1");
        chord(hwnd, &ctrl_shift, '2');
        prompts(program, 3);
        chord(hwnd, &ctrl_shift, '1');
        prompts(program, 4);
        let p = Probe::new(&child, job, hwnd, shots);
        let mut round = 0;
        while begin.elapsed() < Duration::from_secs(minutes * 60) {
            round += 1;
            p.run("a round of everything", 1, |_| {
                line(hwnd, "seq 200000");
                wait(2500);
                "the quick brown fox jumps over the lazy dog ".chars().cycle().take(100).for_each(|c| {
                    key(hwnd, c);
                    wait(65);
                });
                chord(hwnd, &[VK_CONTROL], 'c');
                chord(hwnd, &[VK_MENU], 'd');
                wait(800);
                line(hwnd, "seq 3000");
                chord(hwnd, &[VK_MENU, VK_SHIFT], 'w');
                chord(hwnd, &ctrl_shift, 't');
                wait(800);
                chord(hwnd, &ctrl_shift, 'w');
                (0..2).for_each(|_| chord(hwnd, &[VK_CONTROL], ','));
                chord(hwnd, &ctrl_shift, 'f');
                "19".chars().for_each(|c| key(hwnd, c));
                key(hwnd, '\x1b');
                (0..10).for_each(|i| {
                    let (w, h) = (1200 + i % 5 * 60, 720 + i % 3 * 40);
                    unsafe { SetWindowPos(hwnd, HWND_BOTTOM, 0, 0, w, h, SWP_NOMOVE | SWP_NOACTIVATE) };
                    wait(100);
                });
                tab('1');
                wait(3000);
                tab('2');
                wait(3000);
                tab('3');
                line(hwnd, "dir");
                wait(1000);
                tab('4');
                line(hwnd, &format!("echo {round} >{}/round", in_wsl(shots)));
            });
            let said = || std::fs::read_to_string(format!("{shots}/round")).unwrap_or_default();
            if !until(|| said().trim() == round.to_string()) {
                checks.check(&format!("round {round} reaches the shell, not {:?}", said().trim()), false);
            }
        }
        checks.check(&format!("{round} rounds in {} minutes", begin.elapsed().as_secs() / 60), true);
        close(child, hwnd);
        checks.finish();
    }

    /// The minutes in "soak-60".
    fn soaking(args: &[String]) -> Option<u64> {
        args.get(3)?.strip_prefix("soak-")?.parse().ok()
    }

    fn features(program: &str, shots: &str) {
        let (mut child, _, hwnd, _) = start(program);
        let wait = |ms| sleep(Duration::from_millis(ms));
        let mut area: RECT = unsafe { zeroed() };
        unsafe { GetClientRect(hwnd, &mut area) };
        let (right, bottom) = (area.right as isize, area.bottom as isize);
        let shot = |name: &str| {
            wait(250);
            screenshot(hwnd, &format!("{shots}/{name}.ppm"));
        };
        let post = |message, held, x, y| post(hwnd, message, held, x, y);
        let drag = |from, to| drag(hwnd, from, to);
        let with_ctrl = |work: &dyn Fn()| with_ctrl(hwnd, work);
        focus(hwnd);

        line(hwnd, "cd /usr/lib;r() { printf \"\\e]7501;state=$1\\a\";};r working;sleep 3;r done;sleep 2;r blocked");
        chord(hwnd, &[VK_CONTROL, VK_SHIFT], '2');
        // Blank here, unless SLOW_START is made shorter to see the hint.
        shot("starting");
        wait(2800);
        shot("done");
        wait(2000);
        shot("blocked");
        chord(hwnd, &[VK_CONTROL, VK_SHIFT], 'w');
        wait(300);
        shot("seen");

        click(hwnd, 220 + 20, 16);
        line(hwnd, "yes https://example.com/a?b=c | head -3000");
        wait(1000);
        with_ctrl(&|| {
            post(WM_MOUSEMOVE, 0, 100, 300);
            shot("link");
        });
        drag((right - 5, bottom - 10), (right - 5, bottom / 2));
        post(WM_LBUTTONUP, 0, right - 5, bottom / 2);
        shot("scroll-bar");
        with_ctrl(&|| {
            (0..3).for_each(|_| wheel(hwnd, 1));
            shot("larger");
            (0..3).for_each(|_| wheel(hwnd, -1));
            wait(300);
        });
        chord(hwnd, &[VK_MENU], 'k');
        wait(300);
        shot("cleared");
        line(hwnd, "seq 300");

        (0..2).for_each(|_| click(hwnd, 220 + 100, 16));
        "logs".chars().for_each(|c| key(hwnd, c));
        shot("renaming");
        key(hwnd, '\n');
        drag((220 + 100, 16), (100, 16));
        post(WM_LBUTTONUP, 0, 100, 16);
        shot("moved");

        chord(hwnd, &[VK_CONTROL], '2');
        chord(hwnd, &[VK_MENU], 'd');
        wait(1500);
        line(hwnd, "pwd;sleep 60");
        chord(hwnd, &[VK_MENU, VK_SHIFT], 'w');
        shot("question");
        key(hwnd, '\x1b');
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
        shot("question-for-the-window");
        key(hwnd, '\x1b');
        chord(hwnd, &[VK_CONTROL], '1');
        // The button stays down, because letting go would replace the user's clipboard.
        drag((100, 300), (60, 10));
        wait(500);
        shot("selecting-past-the-edge");

        // As if the computer was switched off.
        let _ = child.kill();
        let _ = child.wait();
        println!("{}", std::fs::read_to_string(Path::new(program).with_file_name("settings.txt")).unwrap_or_default());
        let (child, _, hwnd, _) = start(program);
        screenshot(hwnd, &format!("{shots}/restored.ppm"));
        chord(hwnd, &[VK_CONTROL], '2');
        wait(300);
        screenshot(hwnd, &format!("{shots}/restored-panes.ppm"));
        close(child, hwnd);
    }

    /// Prints whether each check passed. Fails at the end, when the windows are closed.
    #[derive(Default)]
    struct Checks(Cell<bool>);

    impl Checks {
        fn check(&self, name: &str, passed: bool) {
            println!("{} {name}", if passed { "ok  " } else { "FAIL" });
            self.0.set(self.0.get() || !passed);
        }

        fn soon(&self, name: &str, passed: impl FnMut() -> bool) {
            self.check(name, until(passed));
        }

        fn finish(self) {
            std::process::exit(self.0.get().into());
        }
    }

    /// What a program in WSL calls a file of the test.
    fn in_wsl(path: &str) -> String {
        path.replace("C:", "/mnt/c").replace('\\', "/")
    }

    /// The part of settings.txt about the tabs, when it is saved.
    fn saved_tabs(program: &str) -> String {
        let text = std::fs::read_to_string(Path::new(program).with_file_name("settings.txt")).unwrap_or_default();
        text.split_once("\n\n").unwrap_or_default().1.into()
    }

    fn panes(program: &str, shots: &str) {
        let checks = Checks::default();
        let (child, _, hwnd, _) = start(program);
        let wait = |ms| sleep(Duration::from_millis(ms));
        let mut area: RECT = unsafe { zeroed() };
        unsafe { GetClientRect(hwnd, &mut area) };
        let right = area.right as isize;
        let shot = |name: &str| {
            wait(250);
            screenshot(hwnd, &format!("{shots}/{name}.ppm"));
        };
        let (ctrl_shift, alt) = ([VK_CONTROL, VK_SHIFT], [VK_MENU]);
        let settings =
            || std::fs::read_to_string(Path::new(program).with_file_name("settings.txt")).unwrap_or_default();
        focus(hwnd);

        let dot = |tab: isize| color(hwnd, tab * 220 + 40, 20);
        line(hwnd, "sleep 1;false");
        chord(hwnd, &ctrl_shift, '1');
        prompts(program, 2);
        line(hwnd, "sleep 1");
        chord(hwnd, &ctrl_shift, '2');
        prompts(program, 3);
        checks.soon("a command that fails in another tab is shown", || dot(0) == 0xf14c4c);
        checks.soon("one that works too", || dot(1) == 0x23d18b);
        shot("dots");
        line(hwnd, "sleep 1; cmd /c exit 1");
        chord(hwnd, &[VK_CONTROL], '1');
        checks.soon("PowerShell shows it too", || dot(2) == 0xf14c4c && dot(0) != 0xf14c4c);
        chord(hwnd, &[VK_CONTROL], '3');
        chord(hwnd, &ctrl_shift, 'w');
        wait(300);

        chord(hwnd, &[VK_CONTROL], '2');
        (0..2).for_each(|_| click(hwnd, 220 + 100, 16));
        line(hwnd, "again");
        line(hwnd, "cd /usr/lib");
        until(|| saved_tabs(program).contains("/usr/lib"));
        chord(hwnd, &alt, 'd');
        prompts(program, 3);
        line(hwnd, "cd /tmp");
        until(|| saved_tabs(program).contains("/tmp"));
        let before = saved_tabs(program);
        chord(hwnd, &ctrl_shift, 'w');
        let closed = until(|| !saved_tabs(program).contains("again"));
        chord(hwnd, &ctrl_shift, 'z');
        println!("{before}");
        let kept = closed && before.contains("again") && before.contains("/usr/lib") && before.contains("/tmp");
        checks.soon("a tab that was closed comes back", || kept && saved_tabs(program) == before);
        // The new shells start in these folders, so this does not tell when they are ready.
        wait(3000);
        shot("reopened");

        chord(hwnd, &ctrl_shift, 'b');
        shot("together");
        checks.check(
            "every pane has the border",
            color(hwnd, 1, 500) == 0xf5a623 && color(hwnd, right - 1, 500) == 0xf5a623,
        );
        line(hwnd, &format!("touch {}/both-$$", in_wsl(shots)));
        let count = |start: &str| {
            let names = std::fs::read_dir(shots).expect("read the folder").flatten();
            names.filter(|file| file.file_name().to_string_lossy().starts_with(start)).count()
        };
        checks.soon("both panes got what was typed", || count("both-") == 2);
        chord(hwnd, &ctrl_shift, 'b');
        line(hwnd, &format!("touch {}/one-$$", in_wsl(shots)));
        wait(1000);
        checks.soon("only one does afterwards", || count("one-") == 1);
        chord(hwnd, &[VK_MENU, VK_SHIFT], 'w');
        wait(300);

        let enter = format!("{}/enter", in_wsl(shots));
        let got = || std::fs::read_to_string(format!("{shots}/enter")).unwrap_or_default();
        line(hwnd, &format!(r"printf '\e[>1u'; read -rsn7 x; echo ${{x#?}} >{enter}"));
        wait(500);
        chord(hwnd, &[VK_CONTROL], '\n');
        checks.soon("a program that asks can tell Ctrl+Enter from Enter", || got() == "[13;5u\n");
        format!("echo shell >{enter}").chars().for_each(|c| key(hwnd, c));
        chord(hwnd, &[VK_CONTROL], '\n');
        checks.soon("for the shell they are the same", || got() == "shell\n");

        line(hwnd, "seq 300");
        chord(hwnd, &ctrl_shift, 'f');
        "29".chars().for_each(|c| key(hwnd, c));
        shot("found");
        key(hwnd, '\n');
        shot("found-older");
        "x".chars().for_each(|c| key(hwnd, c));
        shot("not-found");
        key(hwnd, '\x1b');
        shot("search-closed");

        chord(hwnd, &[VK_CONTROL], ',');
        (0..4).for_each(|_| click(hwnd, right - 203, 290));
        click(hwnd, right - 98, 290);
        checks.soon("the space and the cursor are saved", || settings().contains("padding=8\ncursor=直線"));
        shot("space-and-line");
        click(hwnd, right - 45, 290);
        key(hwnd, '\x1b');
        shot("underline");
        chord(hwnd, &alt, 'd');
        wait(1500);
        shot("space-in-panes");
        click(hwnd, 440 + 55, 16);
        shot("menu");
        key(hwnd, '\x1b');

        close(child, hwnd);
        checks.finish();
    }

    /// With a program that says what it is told: the keys, and the size of its window.
    fn folding(program: &str, shots: &str) {
        const FOCUSED: u32 = 0x3b8eea;
        let checks = Checks::default();
        let (child, _, hwnd, _) = start(program);
        let wait = |ms| sleep(Duration::from_millis(ms));
        let mut area: RECT = unsafe { zeroed() };
        unsafe { GetClientRect(hwnd, &mut area) };
        let shot = |name: &str| {
            wait(400);
            screenshot(hwnd, &format!("{shots}/{name}.ppm"));
        };
        let alt = [VK_MENU];
        // Whether the left pane has the focus, and the right one. A pane alone has no border.
        let focused = || [1, area.right as isize - 1].map(|x| color(hwnd, x, 500) == FOCUSED);
        let panes = || saved_tabs(program).lines().filter(|line| line.starts_with("pane\t")).count();
        let said = || std::fs::read_to_string(format!("{shots}/said")).unwrap_or_default();
        let sizes = || said().lines().filter(|line| line.contains(' ')).count();
        let to = format!("{}/said", in_wsl(shots));
        focus(hwnd);

        line(hwnd, "cd /usr/lib");
        until(|| saved_tabs(program).contains("/usr/lib"));
        chord(hwnd, &alt, 'z');
        chord(hwnd, &alt, 'x');
        wait(1500);
        checks.check("a shell alone in its tab is not folded", panes() == 1);
        chord(hwnd, &[VK_CONTROL], 'c');
        line(hwnd, &format!("trap 'stty size >>{to}' WINCH; while read x; do echo got-$x >>{to}; done"));
        wait(500);
        chord(hwnd, &alt, 'z');
        checks.soon("a program leaves its place to a shell in the same folder", || {
            saved_tabs(program).matches("\t/usr/lib").count() == 2 && focused() == [false, false]
        });
        wait(2000);
        shot("folded");
        line(hwnd, &format!("echo shell >>{to}"));
        checks.soon("the shell gets the keys, and the program is not told a new size", || said() == "shell\n");

        chord(hwnd, &alt, 'z');
        checks.soon("the program comes back beside the shell", || focused() == [true, false]);
        line(hwnd, "beside");
        checks.soon("and gets the keys", || said().ends_with("got-beside\n"));
        // The shell runs the trap when the line is complete.
        checks.check("and was told its new size", sizes() == 1);
        shot("beside");
        chord(hwnd, &alt, 'z');
        checks.soon("it is folded again", || focused() == [false, false]);
        chord(hwnd, &alt, 'x');
        wait(500);
        line(hwnd, "alone");
        checks.soon("then it fills the tab", || said().ends_with("got-alone\n") && focused() == [false, false]);
        let before = sizes();
        chord(hwnd, &alt, 'x');
        wait(500);
        line(hwnd, &format!("echo again >>{to}"));
        checks.soon("and then the shell does", || said().ends_with("again\n") && focused() == [false, false]);
        (0..4).for_each(|_| {
            chord(hwnd, &alt, 'x');
            wait(300);
        });

        line(hwnd, "exit");
        checks.soon("without the shell the program is alone", || panes() == 1 && focused() == [false, false]);
        line(hwnd, "last");
        checks.soon("and gets the keys again", || said().ends_with("got-last\n"));
        checks.check("it kept its size while they took turns", sizes() == before);
        chord(hwnd, &[VK_CONTROL], 'c');
        println!("{}", said());

        line(hwnd, "sleep 4; false");
        chord(hwnd, &alt, 'z');
        checks.soon("a command that fails while it is folded is shown on the tab", || color(hwnd, 40, 20) == 0xf14c4c);
        shot("failed");
        click(hwnd, 220 + 55, 16);
        shot("menu");
        key(hwnd, '\x1b');
        chord(hwnd, &alt, 'z');
        checks.soon("until the user looks at it", || color(hwnd, 40, 20) != 0xf14c4c && focused() == [true, false]);

        close(child, hwnd);
        checks.finish();
    }

    fn closing(program: &str, shots: &str) {
        let checks = Checks::default();
        let (mut child, _, hwnd, _) = start(program);
        let wait = |ms| sleep(Duration::from_millis(ms));
        let mut area: RECT = unsafe { zeroed() };
        unsafe { GetClientRect(hwnd, &mut area) };
        let ctrl_shift = [VK_CONTROL, VK_SHIFT];
        let tabs = || saved_tabs(program).lines().filter(|line| line.starts_with("tab\t")).count();
        let note = format!("ps -o ppid= -p $PPID >>{}/inits", in_wsl(shots));
        let open = |key| {
            chord(hwnd, &ctrl_shift, key);
            prompts(program, 2);
            if key == '1' {
                line(hwnd, &note);
            }
        };
        focus(hwnd);
        line(hwnd, &note);

        open('1');
        line(hwnd, "false");
        line(hwnd, "exit");
        checks.soon("the tab closes with its shell, whatever the last command returned", || tabs() == 1);
        open('2');
        line(hwnd, "exit 3");
        checks.soon("PowerShell too", || tabs() == 1);

        open('1');
        line(hwnd, "sleep 100");
        wait(500);
        chord(hwnd, &ctrl_shift, 'w');
        wait(500);
        screenshot(hwnd, &format!("{shots}/question.ppm"));
        key(hwnd, '\x1b');
        wait(500);
        checks.check("it asks while a program is running", tabs() == 2);
        chord(hwnd, &[VK_CONTROL], ',');
        wait(400);
        click(hwnd, area.right as isize - 98, 868);
        wait(400);
        screenshot(hwnd, &format!("{shots}/setting.ppm"));
        let settings = std::fs::read_to_string(Path::new(program).with_file_name("settings.txt")).unwrap_or_default();
        checks.check("that can be turned off", settings.contains("\nask=false\n"));
        key(hwnd, '\x1b');
        chord(hwnd, &ctrl_shift, 'w');
        checks.soon("then it does not ask for a tab", || tabs() == 1);
        line(hwnd, "yes");
        wait(500);
        unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
        checks.soon("nor for the window", || child.try_wait().is_ok_and(|s| s.is_some_and(|s| s.success())));

        let inits = std::fs::read_to_string(format!("{shots}/inits")).unwrap_or_default();
        let inits = inits.split_whitespace().collect::<Vec<_>>().join(",");
        let left = || {
            let ps = Command::new("wsl.exe").args(["-e", "ps", "-o", "args=", "-p", &inits, "--ppid", &inits]).output();
            String::from_utf8_lossy(&ps.expect("run ps in WSL").stdout).into_owned()
        };
        checks.soon("nothing is left in WSL", || left().is_empty());
        println!("{inits} {}", left());
        let _ = child.kill();
        checks.finish();
    }

    fn files(program: &str, shots: &str) {
        let checks = Checks::default();
        // Connections of this test must not reach a computer.
        let shared = std::env::var("WSLENV").unwrap_or_default();
        let said = format!("{}/connected", in_wsl(shots));
        unsafe {
            std::env::set_var("WSLENV", format!("{shared}:BASH_FUNC_ssh%%"));
            std::env::set_var("BASH_FUNC_ssh%%", format!("() {{ echo \"$1\" >{said}; }}"));
        }
        let (child, _, hwnd, _) = start(program);
        let wait = |ms| sleep(Duration::from_millis(ms));
        let shot = |name: &str| {
            wait(300);
            screenshot(hwnd, &format!("{shots}/{name}.ppm"));
        };
        let read =
            |name: &str| std::fs::read_to_string(format!("{shots}/{name}")).unwrap_or_default().trim().to_string();
        let folder = || {
            saved_tabs(program).lines().last().and_then(|line| line.split('\t').nth(3)).unwrap_or_default().to_string()
        };
        let ctrl_shift = [VK_CONTROL, VK_SHIFT];
        let row = |row: isize| 72 + 24 * row + 12;
        let right_click = |x, y| {
            post(hwnd, WM_MOUSEMOVE, 0, x, y);
            post(hwnd, WM_RBUTTONDOWN, 2, x, y);
            post(hwnd, WM_RBUTTONUP, 0, x, y);
            wait(200);
        };
        focus(hwnd);

        let work = format!("{}/work", in_wsl(shots));
        line(
            hwnd,
            &format!(
                "mkdir -p {work}/a/sub {work}/b;touch {work}/a/one \"{work}/x y.txt\";ln -s /usr {work}/link;cd {work}"
            ),
        );
        chord(hwnd, &ctrl_shift, 'e');
        wait(700);
        shot("files");
        click(hwnd, 100, row(0));
        wait(300);
        shot("unfolded");
        // a, sub, one, b, link, x y.txt
        click(hwnd, 100, row(4));
        wait(300);
        shot("link-unfolded");
        click(hwnd, 100, row(4));
        wait(700);
        "echo ".chars().for_each(|c| key(hwnd, c));
        (0..2).for_each(|_| click(hwnd, 100, row(5)));
        line(hwnd, &format!(">{}/typed", in_wsl(shots)));
        checks.soon("two clicks type the path", || read("typed") == format!("{work}/x y.txt"));
        right_click(100, row(1));
        shot("menu-of-a-folder");
        // Paste, copy, a line, then cd.
        click(hwnd, 200, row(1) + 4 + 64 + 9 + 16);
        checks.soon("the shell goes to a folder of the list", || folder() == format!("{work}/a/sub"));
        shot("list-follows");

        click(hwnd, 100, 54);
        chord(hwnd, &[VK_CONTROL], '\x08');
        "~/git/VDITerm".chars().for_each(|c| key(hwnd, c));
        shot("typing-a-path");
        key(hwnd, '\n');
        wait(500);
        shot("apart");
        checks.check("another folder in the list does not move the shell", folder() == format!("{work}/a/sub"));
        line(hwnd, "cd ..");
        wait(500);
        shot("still-apart");
        click(hwnd, 100, 72 + 16);
        wait(500);
        shot("following-again");

        drag(hwnd, (280, 500), (400, 500));
        post(hwnd, WM_LBUTTONUP, 0, 400, 500);
        wait(300);
        let settings = std::fs::read_to_string(Path::new(program).with_file_name("settings.txt")).unwrap_or_default();
        checks.check("the list can be made wider", settings.contains("files=true\nfiles_width=400\n"));
        chord(hwnd, &ctrl_shift, '2');
        prompts(program, 2);
        shot("files-of-windows");
        chord(hwnd, &ctrl_shift, 'w');
        wait(300);

        line(hwnd, &format!("type -t ssh >{}/kind", in_wsl(shots)));
        let harmless = until(|| read("kind") == "function");
        checks.check("ssh is not the real one", harmless);
        chord(hwnd, &ctrl_shift, 'h');
        wait(1500);
        shot("hosts");
        "ua fm".chars().for_each(|c| key(hwnd, c));
        shot("hosts-found");
        if harmless {
            key(hwnd, '\n');
            checks.soon("a tab is opened and connects", || read("connected").contains("uat"));
            wait(500);
            shot("connected");
            checks.check("it stays open", saved_tabs(program).matches("tab\t").count() == 2);
        }
        close(child, hwnd);
        let _ = Command::new("wsl.exe").args(["-e", "rm", "-r", &work]).status();
        checks.finish();
    }

    /// What this program does under another name: a shell that says where it is, as some do without being asked to.
    fn pretend() {
        use std::io::Write;
        if std::env::current_exe().is_ok_and(|program| program.ends_with("vm.exe")) {
            return pretend_old_vm();
        }
        let args = std::env::args().skip(1).collect::<Vec<_>>().join(" ");
        unsafe { SetConsoleMode(GetStdHandle(-11i32 as u32), 7) };
        loop {
            let folder = std::env::current_dir().expect("a folder").display().to_string();
            let folder = if args.is_empty() { folder } else { folder.replace('\\', "/") };
            print!("\x1b]9;9;{folder}\x07{folder}$ ");
            let _ = std::io::stdout().flush();
            let mut line = String::new();
            if std::io::stdin().read_line(&mut line).is_err() || line.trim() == "exit" {
                std::process::exit(3);
            }
            match line.trim().split_once(' ') {
                Some(("cd", path)) => drop(std::env::set_current_dir(path)),
                Some(("how", path)) => {
                    let here = std::env::var("CHERE_INVOKING").unwrap_or_default();
                    std::fs::write(path, format!("{args} {here}")).expect("write how it was started");
                }
                _ => {}
            }
        }
    }

    /// What this program does as vm.exe: it writes down what it is told, and does not know --os until it is updated, for
    /// which there has to be a newer version. A new machine is only starting until its pane is closed.
    fn pretend_old_vm() {
        use std::io::Write;
        let place = |name: &str| std::env::current_exe().expect("this program").with_file_name(name);
        let told = std::env::args().skip(2).collect::<Vec<_>>().join(" ");
        let log = std::fs::OpenOptions::new().create(true).append(true).open(place(VM_LOG));
        // In one piece: two of them can run at the same time.
        log.expect("a file for that").write_all((told.clone() + "\n").as_bytes()).expect("write it down");
        let new = place(VM_UPDATED).exists();
        match told.split(' ').next().unwrap_or_default() {
            "version" => println!(r#"{{"version":"{}"}}"#, if new { "0.3.0" } else { "0.2.0" }),
            "ls" => println!("[]"),
            "qemu" => println!(r#"{{"path":"C:\\qemu"}}"#),
            "update" => {
                eprintln!(r#"{{"event":"downloading","code":"vm","percent":50}}"#);
                sleep(Duration::from_secs(2));
                let _ = std::fs::rename(place(VM_NEWER), place(VM_UPDATED));
            }
            "new" if new => {
                eprintln!(r#"{{"event":"starting"}}"#);
                let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
            }
            _ => {
                eprintln!(r#"{{"event":"error","text":"usage"}}"#);
                std::process::exit(2);
            }
        }
    }

    const VM_LOG: &str = "vm.log";
    const VM_NEWER: &str = "vm.newer";
    const VM_UPDATED: &str = "vm.updated";

    const CMD: &str = "命令提示字元";
    fn program_files() -> PathBuf {
        std::env::var("PROGRAM_FILES").map_or(r"C:\Program Files".into(), PathBuf::from)
    }

    fn other_shells() -> [(&'static str, PathBuf, &'static str); 3] {
        [
            ("PowerShell 7", program_files().join(r"PowerShell\7\pwsh.exe"), r"cd C:\Windows"),
            ("Git Bash", program_files().join(r"Git\git-bash.exe"), "cd /c/Windows"),
            (CMD, r"C:\Windows\System32\cmd.exe".into(), r"cd /d C:\Windows"),
        ]
    }

    fn shells(program: &str, shots: &str) {
        let checks = Checks::default();
        let this = std::env::current_exe().expect("this program");
        let place = |name: &str| format!(r"{shots}\{name}");
        let [own, git, bash] = [r"my tools\echo shell.exe", r"Git\git-bash.exe", r"Git\bin\bash.exe"].map(place);
        for copy in [&own, &git, &bash] {
            std::fs::create_dir_all(Path::new(copy).parent().unwrap()).unwrap();
            std::fs::copy(&this, copy).unwrap();
        }
        std::fs::create_dir_all(place(r"work\one & two")).unwrap();
        std::fs::write(place(r"work\x y.txt"), "").unwrap();

        let (own_path, others) = (program_files(), std::env::var("PATH").unwrap_or_default());
        let own_path = own_path.display();
        unsafe { std::env::set_var("PATH", format!(r"{own_path}\PowerShell\7;{own_path}\Git\cmd;{others}")) };
        let (mut child, _, hwnd, _) = start(program);
        let wait = |ms| sleep(Duration::from_millis(ms));
        let mut area: RECT = unsafe { zeroed() };
        unsafe { GetClientRect(hwnd, &mut area) };
        let right = area.right as isize;
        let shot = |hwnd, name: &str| {
            wait(400);
            screenshot(hwnd, &format!("{shots}/{name}.ppm"));
        };
        let settings =
            || std::fs::read_to_string(Path::new(program).with_file_name("settings.txt")).unwrap_or_default();
        let tabs = || saved_tabs(program).matches("tab\t").count();
        // Where the panes of a shell are.
        let folders = |shell: &str| {
            let (tabs, start) = (saved_tabs(program), format!("pane\t{shell}\t"));
            let panes = tabs.lines().filter(|line| line.starts_with(&start));
            panes.map(|line| line.split('\t').nth(3).unwrap().to_string()).collect::<Vec<_>>()
        };
        let (ctrl_shift, windows, system) = ([VK_CONTROL, VK_SHIFT], r"C:\Windows", r"C:\Windows\System32");
        let menu = |hwnd, tabs: isize| click(hwnd, tabs * 220 + 55, 16);
        focus(hwnd);

        let (there, missing): (Vec<_>, Vec<_>) = other_shells().into_iter().partition(|(_, path, _)| path.exists());
        missing.iter().for_each(|(name, ..)| println!("SKIP {name} is not on this computer"));
        let item = |i: usize| 38 + 4 + 32 * (2 + i as isize) + 16;
        for (i, (name, _, to_windows)) in there.iter().enumerate() {
            menu(hwnd, 1);
            shot(hwnd, "menu");
            click(hwnd, 220 + 120, item(i));
            prompts(program, 2);
            checks.check(&format!("{name} opens from the menu"), folders(name).len() == 1);
            line(hwnd, to_windows);
            checks.soon("it tells its folder", || folders(name) == [windows]);
            chord(hwnd, &[VK_MENU], 'd');
            until(|| folders(name).len() == 2);
            wait(1500);
            line(hwnd, "cd System32");
            checks.soon("a second pane starts in the same one", || folders(name) == [windows, system]);
            line(hwnd, "echo 1");
            "abc".chars().for_each(|c| key(hwnd, c));
            shot(hwnd, &format!("panes-{i}"));
            chord(hwnd, &[VK_MENU], 'k');
            shot(hwnd, &format!("cleared-{i}"));
            chord(hwnd, &[VK_CONTROL], 'c');
            line(hwnd, "exit");
            checks.soon("the pane closes with its shell", || folders(name) == [windows]);
            line(hwnd, "ping -n 100 127.0.0.1");
            wait(1500);
            chord(hwnd, &ctrl_shift, 'w');
            shot(hwnd, &format!("question-{i}"));
            key(hwnd, '\x1b');
            wait(500);
            checks.check("it asks while a program is running", tabs() == 2);
            chord(hwnd, &[VK_CONTROL], 'c');
            wait(1000);
            chord(hwnd, &ctrl_shift, 'w');
            checks.soon("but not when that has ended", || tabs() == 1);
        }

        menu(hwnd, 1);
        click(hwnd, 220 + 120, item(there.len() - 1));
        prompts(program, 2);
        line(hwnd, &format!("cd /d {}", place("work")));
        until(|| folders(CMD) == [place("work")]);
        chord(hwnd, &ctrl_shift, 'e');
        wait(700);
        "copy ".chars().for_each(|c| key(hwnd, c));
        (0..2).for_each(|_| click(hwnd, 100, 72 + 24 + 12));
        line(hwnd, "copied");
        checks.soon("a file of the list is typed with quotes", || Path::new(&place(r"work\copied")).exists());
        let folder = (100, 72 + 12);
        post(hwnd, WM_MOUSEMOVE, 0, folder.0, folder.1);
        post(hwnd, WM_RBUTTONDOWN, 2, folder.0, folder.1);
        post(hwnd, WM_RBUTTONUP, 0, folder.0, folder.1);
        shot(hwnd, "files");
        click(hwnd, 200, folder.1 + 4 + 64 + 9 + 16);
        checks.soon("and cmd goes to a folder of the list", || folders(CMD) == [place(r"work\one & two")]);
        chord(hwnd, &ctrl_shift, 'e');

        // Below the rows of two shells each, a program takes the place of the button that asks for one.
        let button = 480 + 38 * (2 + there.len()).div_ceil(2) as isize;
        let choose = |y, path: &str| {
            click(hwnd, right - 180, y);
            until(|| !asking(child.id()).1.is_null());
            // It empties the field once more.
            wait(1500);
            choose_file(asking(child.id()), path);
        };
        let open = |hwnd| chord(hwnd, &ctrl_shift, 't');
        chord(hwnd, &[VK_CONTROL], ',');
        shot(hwnd, "settings");
        choose(button, &own);
        let echo = format!("echo shell|{own}");
        let default = |shell: &str| settings().contains(&format!("\nshell={shell}\n"));
        let added = |shell: &str| settings().contains(&format!("\nprogram={shell}\n"));
        checks.soon("a program that the user chooses is the default", || default(&echo) && added(&echo));
        shot(hwnd, "settings-with-a-program");
        choose(button + 38, r"C:\Windows\System32\cmd.exe");
        checks.soon("one that is known is not added", || default(CMD) && settings().matches("\nprogram=").count() == 1);
        choose(button + 38, &bash);
        let git = format!("git-bash|{git}");
        checks.soon("Git Bash is known by its folder", || default(&git) && added(&git));
        shot(hwnd, "settings-with-two-programs");
        key(hwnd, '\x1b');
        open(hwnd);
        prompts(program, 3);
        line(hwnd, &format!("how {}", place("how")));
        checks.soon("and started as one", || {
            std::fs::read_to_string(place("how")).is_ok_and(|how| how == "--login -i 1")
        });
        line(hwnd, "cd /Windows");
        checks.soon("its folder is one of Windows", || folders(&git) == [windows]);
        chord(hwnd, &ctrl_shift, 'w');
        until(|| tabs() == 2);

        chord(hwnd, &[VK_CONTROL], ',');
        wait(300);
        click(hwnd, right - 260, button);
        checks.soon("the user goes back to another program", || default(&echo));
        key(hwnd, '\x1b');
        open(hwnd);
        prompts(program, 3);
        line(hwnd, r"cd C:\Windows");
        until(|| folders(&echo) == [windows]);
        chord(hwnd, &[VK_MENU], 'd');
        until(|| folders(&echo).len() == 2);
        wait(1000);
        line(hwnd, "cd System32");
        checks.soon("a program that tells its folder is followed", || folders(&echo) == [windows, system]);
        shot(hwnd, "program");
        line(hwnd, "exit");
        checks.soon("and its pane closes with it", || folders(&echo) == [windows]);

        // As if the computer was switched off, and the program was gone afterwards.
        let _ = child.kill();
        let _ = child.wait();
        checks.soon("the program ends with it", || std::fs::rename(place("my tools"), place("away")).is_ok());
        let before = saved_tabs(program);
        let (child, _, hwnd, _) = start(program);
        focus(hwnd);
        shot(hwnd, "program-is-gone");
        key(hwnd, 'x');
        wait(500);
        let same = saved_tabs(program) == before && folders(&echo) == [windows];
        checks.check("the window opens with the same tabs", same);
        open(hwnd);
        wait(1000);
        line(hwnd, "x");
        shot(hwnd, "a-new-tab-without-program");
        checks.check("a new tab says it too, and stays whatever is typed", folders(&echo).len() == 2);
        chord(hwnd, &ctrl_shift, 'w');
        checks.soon("it can be closed", || tabs() == 3);
        chord(hwnd, &[VK_CONTROL], '2');
        line(hwnd, r"cd ..\..");
        checks.soon("cmd is back in its folder", || folders(CMD) == [shots]);

        chord(hwnd, &[VK_CONTROL], ',');
        wait(300);
        click(hwnd, right - 48, button);
        checks.soon("a program can be removed, and WSL is the default", || default("WSL") && !added(&echo));
        checks.check("only that one", added(&git));
        shot(hwnd, "removed");
        key(hwnd, '\x1b');
        close(child, hwnd);
        ["my tools", "away", "Git", "work"].iter().for_each(|name| drop(std::fs::remove_dir_all(place(name))));
        checks.finish();
    }

    /// The window that asks where to save, and the field for the name in it.
    unsafe extern "system" fn dialog(hwnd: HWND, found: LPARAM) -> i32 {
        let found = unsafe { &mut *(found as *mut (u32, HWND)) };
        let (mut pid, mut class) = (0, [0u16; 16]);
        let length = unsafe {
            GetWindowThreadProcessId(hwnd, &mut pid);
            GetClassNameW(hwnd, class.as_mut_ptr(), 16)
        };
        let class = String::from_utf16_lossy(&class[..length as usize]);
        let wanted = if found.0 == 0 { class == "Edit" } else { pid == found.0 && class == "#32770" };
        let wanted = wanted && unsafe { IsWindowVisible(hwnd) } != 0;
        if wanted {
            found.1 = hwnd;
        }
        !wanted as i32
    }

    /// The window in which this process asks for a file, and the field for its name.
    fn asking(process: u32) -> (HWND, HWND) {
        let mut asking: (u32, HWND) = (process, null_mut());
        let mut field: (u32, HWND) = (0, null_mut());
        unsafe {
            EnumWindows(Some(dialog), &mut asking as *mut _ as LPARAM);
            EnumChildWindows(asking.1, Some(dialog), &mut field as *mut _ as LPARAM);
        }
        (asking.1, field.1)
    }

    fn choose_file((asking, field): (HWND, HWND), path: &str) {
        unsafe {
            SendMessageW(field, WM_SETTEXT, 0, wide(path).as_ptr() as LPARAM);
            PostMessageW(asking, WM_COMMAND, IDOK as usize, 0);
        }
        until(|| unsafe { IsWindow(asking) } == 0);
        sleep(Duration::from_secs(1));
    }

    fn saving(program: &str, shots: &str) {
        let checks = Checks::default();
        let (child, _, hwnd, _) = start(program);
        focus(hwnd);
        line(hwnd, "clear;printf '\\u4e2d\\u6587\\n';seq 3000;printf 'a\\tb\\n'");
        sleep(Duration::from_secs(1));
        chord(hwnd, &[VK_CONTROL, VK_SHIFT], 's');
        sleep(Duration::from_secs(3));
        let asking = asking(child.id());
        checks.check("it asks where", !asking.0.is_null());
        let mut name = [0u16; 256];
        unsafe { SendMessageW(asking.1, WM_GETTEXT, 256, name.as_mut_ptr() as LPARAM) };
        println!("name: {}", String::from_utf16_lossy(&name).trim_end_matches('\0'));
        let path = format!("{shots}\\saved");
        choose_file(asking, &path);
        let text = std::fs::read_to_string(format!("{path}.txt")).unwrap_or_default();
        let lines: Vec<_> = text.lines().collect();
        println!("{} lines, {:?} … {:?}", lines.len(), &lines[..lines.len().min(3)], lines.last());
        let numbers = lines.iter().filter(|line| line.parse::<u32>().is_ok()).count();
        checks.check("all of the text is in the file", numbers == 3000 && lines.contains(&"中文"));
        let _ = std::fs::remove_file(format!("{path}.txt"));
        close(child, hwnd);
        checks.finish();
    }

    fn copying(program: &str, shots: &str) {
        let mut clipboard = arboard::Clipboard::new().expect("open the clipboard");
        let checks = Checks::default();
        let (child, _, hwnd, _) = start(program);
        let wait = |ms| sleep(Duration::from_millis(ms));
        let mut area: RECT = unsafe { zeroed() };
        unsafe { GetClientRect(hwnd, &mut area) };
        // The default size of the text, below the tabs. Rows and columns are counted from 0.
        let row = |row: isize| 36 + 18 * row + 9;
        let rows = (area.bottom as isize - 36) / 18;
        let copied = |clipboard: &mut arboard::Clipboard, expected: &str| {
            let mut now = || clipboard.get_text().unwrap_or_default().replace("\r\n", "\n");
            until(|| now() == expected) || {
                println!("{:?}", now());
                false
            }
        };
        let release = |x, y| post(hwnd, WM_LBUTTONUP, 0, x, y);
        let ctrl_shift = [VK_CONTROL, VK_SHIFT];
        focus(hwnd);

        chord(hwnd, &[VK_MENU], 'k');
        wait(300);
        let mixed = "中文，a\u{301} 👨‍👩‍👧 ❤️ 1️⃣ end";
        let escaped: String = mixed.chars().map(|c| format!("\\U{:08x}", c as u32)).collect();
        line(hwnd, &format!("clear;printf '{escaped}\\n';printf 'ab%.0s' {{1..150}};echo;echo one two-three four"));
        // Again until the output is there. Clicks that are close to the last ones would count as more.
        let clicks = |clipboard: &mut arboard::Clipboard, times: usize, (x, y): (isize, isize), expected: &str| {
            let _ = clipboard.clear();
            let mut now = String::new();
            until(|| {
                wait(600);
                (0..times).for_each(|_| click(hwnd, x, y));
                now = clipboard.get_text().unwrap_or_default().replace("\r\n", "\n");
                now == expected
            }) || {
                println!("{now:?}");
                false
            }
        };
        let line_is = |clipboard: &mut arboard::Clipboard, line: isize, text: &str| {
            clicks(clipboard, 3, (50, row(line)), &format!("{text}\n"))
        };
        checks.check("three clicks copy a line with Chinese and emoji", line_is(&mut clipboard, 0, mixed));
        checks.check("a line on two rows is copied as one", line_is(&mut clipboard, 1, &"ab".repeat(150)));
        checks.check("two clicks copy a word", clicks(&mut clipboard, 2, (60, row(3)), "two-three"));
        screenshot(hwnd, &format!("{shots}/word.ppm"));

        let _ = clipboard.set_text("before");
        chord(hwnd, &ctrl_shift, 'c');
        checks.check("the shortcut copies", copied(&mut clipboard, "two-three"));
        line(hwnd, "clear;printf '\\e]52;c;aGVsbG8=\\a'");
        checks.check("a program copies", copied(&mut clipboard, "hello"));
        let _ = clipboard.set_text("clear;echo 貼上 $((40+2))");
        chord(hwnd, &ctrl_shift, 'v');
        wait(300);
        key(hwnd, '\n');
        checks.check("pasted, run and copied", line_is(&mut clipboard, 0, "貼上 42"));

        let echo = || {
            "clear;echo ".chars().for_each(|c| key(hwnd, c));
            chord(hwnd, &ctrl_shift, 'v');
            wait(300);
            key(hwnd, '\n');
        };
        for (name, text, shown) in [
            ("a path is pasted as WSL knows it", "C:\\Windows\\win.ini\r\n", "/mnt/c/Windows/win.ini"),
            ("a sentence with a path is not changed", "'see C:\\a'", "see C:\\a"),
        ] {
            let _ = clipboard.set_text(text);
            echo();
            checks.check(name, line_is(&mut clipboard, 0, shown));
        }
        let _ = clipboard.clear();
        let _ = clipboard.set().file_list(&[Path::new(program), Path::new("C:\\Program Files")]);
        echo();
        let files = format!("{} /mnt/c/Program Files", in_wsl(program));
        checks.check("copied files are pasted as their paths", line_is(&mut clipboard, 0, &files));

        chord(hwnd, &ctrl_shift, '2');
        prompts(program, 2);
        let ran = |i: usize| Path::new(shots).join(format!("ran{i}")).exists();
        let _ = clipboard.set_text(format!("echo 1 >'{shots}\\ran1'\r\necho 2 >'{shots}\\ran2'\r\n"));
        chord(hwnd, &ctrl_shift, 'v');
        wait(500);
        screenshot(hwnd, &format!("{shots}/question.ppm"));
        key(hwnd, '\x1b');
        wait(500);
        checks.check("PowerShell gets nothing before the user agrees", !ran(1));
        chord(hwnd, &ctrl_shift, 'v');
        wait(300);
        key(hwnd, '\n');
        until(|| ran(1));
        wait(500);
        checks.check("the last line waits for Enter", ran(1) && !ran(2));
        key(hwnd, '\n');
        checks.soon("then it runs too", || ran(2));
        (1..=2).for_each(|i| drop(std::fs::remove_file(format!("{shots}/ran{i}"))));
        chord(hwnd, &ctrl_shift, 'w');
        wait(300);

        line(hwnd, "seq 3000");
        wait(1000);
        // The last row is the prompt.
        let number = |row: isize| 3000 - (rows - 2 - row);
        drag(hwnd, (2, row(10)), (4 * 9 - 2, row(12)));
        release(4 * 9 - 2, row(12));
        let lines = |from: isize, to: isize| (from..=to).map(|n| n.to_string()).collect::<Vec<_>>().join("\n");
        checks.check("dragging copies", copied(&mut clipboard, &lines(number(10), number(12))));
        // About 57 lines every 40 ms, until the top.
        drag(hwnd, (4 * 9 - 2, row(12)), (2, -1000));
        wait(4000);
        screenshot(hwnd, &format!("{shots}/dragged-past-the-top.ppm"));
        release(2, -1000);
        let (end, mut now) = (format!(" seq 3000\n{}", lines(1, number(12))), String::new());
        let all = until(|| {
            now = clipboard.get_text().unwrap_or_default().replace("\r\n", "\n");
            now.ends_with(&end)
        });
        checks.check("dragging past the top copies every line up to there", all);

        close(child, hwnd);
        checks.finish();
    }

    fn two_windows(program: &str, shots: &str) {
        let checks = Checks::default();
        let saved = || {
            sleep(Duration::from_millis(1000));
            let text = std::fs::read_to_string(Path::new(program).with_file_name("settings.txt")).unwrap_or_default();
            let (settings, tabs) = text.split_once("\n\n").unwrap_or_default();
            (settings.to_string(), tabs.to_string())
        };
        let rename = |hwnd, name: &str| {
            (0..2).for_each(|_| click(hwnd, 100, 16));
            line(hwnd, name);
        };
        let open = || {
            let (child, _, hwnd, _) = start(program);
            focus(hwnd);
            (child, hwnd)
        };

        let first = open();
        rename(first.1, "first");
        chord(first.1, &[VK_CONTROL, VK_SHIFT], 't');
        let (settings, tabs) = saved();
        checks.check("the first window saves its tabs", tabs.contains("\tfirst") && tabs.matches("tab\t").count() == 2);

        let second = open();
        screenshot(second.1, &format!("{shots}/second.ppm"));
        rename(second.1, "second");
        checks.check("the second does not", saved() == (settings.clone(), tabs.clone()));
        post(second.1, WM_MOUSEMOVE, 0, 100, 300);
        with_ctrl(second.1, &|| wheel(second.1, 1));
        let (larger, same) = saved();
        checks
            .check("a setting changed in the second is saved, and keeps the tabs", larger != settings && same == tabs);
        rename(first.1, "again");
        let (settings, tabs) = saved();
        checks.check("the first still saves, and keeps that setting", settings == larger && tabs.contains("again"));

        close(first.0, first.1);
        checks.check("closing the first keeps its tabs", saved().1 == tabs);
        let third = open();
        screenshot(third.1, &format!("{shots}/third.ppm"));
        chord(third.1, &[VK_CONTROL], '1');
        rename(third.1, "third");
        let (_, tabs) = saved();
        let restored = tabs.contains("third") && tabs.matches("tab\t").count() == 2;
        checks.check("the third takes over, although the second is still open", restored);
        close(second.0, second.1);
        checks.check("closing the second changes nothing", saved().1 == tabs);
        close(third.0, third.1);
        checks.finish();
    }

    /// As in scripts/drive.sh.
    const RELEASES: &str = "127.0.0.1:47123";
    const VM_RELEASES: &str = "127.0.0.1:47124";

    /// Offer releases like GitHub does. `file` has what belongs to a path. The second half of it waits for `gate`.
    fn serve(address: &str, gate: Arc<Mutex<()>>, file: impl Fn(&str) -> Vec<u8> + Send + 'static) {
        use std::io::{BufRead, BufReader, Write};
        let server = std::net::TcpListener::bind(address).expect("no other test like this");
        std::thread::spawn(move || {
            for mut stream in server.incoming().flatten() {
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok);
                let request = lines.next().unwrap_or_default();
                lines.find(|line| line.is_empty());
                let body = file(request.split(' ').nth(1).unwrap_or_default());
                let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let (first, second) = body.split_at(body.len() / 2);
                let _ = stream.write_all(&[head.as_bytes(), first].concat());
                drop(gate.lock());
                let _ = stream.write_all(second);
            }
        });
    }

    /// The file of the newest release of a program at this path, which is its list or its archive.
    fn released(path: &str, program: &str, version: &str, data: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let name = program.trim_end_matches(".exe").to_lowercase();
        if path == "/latest/download/latest.txt" {
            let mut sum = [0u8; 32];
            let (kind, length) = (BCRYPT_SHA256_ALG_HANDLE, data.len() as u32);
            unsafe { BCryptHash(kind, null(), 0, data.as_ptr(), length, sum.as_mut_ptr(), 32) };
            let sum = sum.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
            return format!("{version}\n{sum}  {program}\n").into_bytes();
        }
        assert_eq!(path, format!("/download/v{version}/{name}-{version}-windows-amd64.zip"));
        let mut archive = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        archive.start_file(program, zip::write::SimpleFileOptions::default()).unwrap();
        archive.write_all(data).unwrap();
        archive.finish().unwrap().into_inner()
    }

    fn updating(program: &str, shots: &str) {
        let checks = Checks::default();
        // The same program, but longer.
        let old = std::fs::read(program).unwrap();
        let version = |more: usize| [old.clone(), vec![0; more]].concat();
        let release = Arc::new(Mutex::new(("99.0.1", version(1))));
        let newest = release.clone();
        serve(RELEASES, Arc::default(), move |path| {
            let (version, new) = newest.lock().unwrap().clone();
            released(path, "VDITerm.exe", version, &new)
        });
        let installed =
            |more: usize| std::fs::metadata(program).is_ok_and(|file| file.len() == (old.len() + more) as u64);
        let left = || {
            let files = Path::new(program).with_file_name("").read_dir().unwrap().flatten();
            let names = files.map(|file| file.file_name().into_string().unwrap());
            names.filter(|name| [".old", ".new", ".lock"].iter().any(|end| name.ends_with(end))).count()
        };
        let shot = |hwnd, name: &str| {
            sleep(Duration::from_millis(400));
            screenshot(hwnd, &format!("{shots}/{name}.ppm"));
        };
        let settings = |hwnd| {
            chord(hwnd, &[VK_CONTROL], ',');
            sleep(Duration::from_millis(400));
        };
        // Wait for the window that takes the place of another one.
        let next = |mut child: Child, job| {
            let ended = until(|| child.try_wait().unwrap().is_some_and(|status| status.success()));
            let mut found: (u32, HWND) = (0, null_mut());
            let opened = until(|| {
                started(job).into_iter().any(|pid| {
                    found.0 = pid as u32;
                    unsafe { EnumWindows(Some(find), &mut found as *mut _ as LPARAM) };
                    !found.1.is_null()
                })
            });
            checks.check("the old window ends and a new one opens", ended && opened);
            unsafe { AttachThreadInput(GetCurrentThreadId(), GetWindowThreadProcessId(found.1, null_mut()), 1) };
            sleep(Duration::from_secs(3));
            focus(found.1);
            found
        };

        let (child, job, hwnd, _) = start(program);
        focus(hwnd);
        let mut area: RECT = unsafe { zeroed() };
        unsafe { GetClientRect(hwnd, &mut area) };
        let (automatic, button) = (area.right as isize - 262, area.right as isize - 98);
        line(hwnd, "cd /usr/lib");
        chord(hwnd, &[VK_MENU], 'd');
        prompts(program, 2);
        let tabs = saved_tabs(program);
        settings(hwnd);
        click(hwnd, button, 944);
        sleep(Duration::from_secs(2));
        shot(hwnd, "found");
        checks.check("nothing is installed before the user says so", installed(0) && left() == 0);
        click(hwnd, button, 944);
        checks.soon("the new program is installed", || installed(1));
        shot(hwnd, "installed");
        checks.check("the old one stays while it runs", left() == 1);
        line(hwnd, "sleep 100");
        sleep(Duration::from_millis(500));
        click(hwnd, button, 944);
        shot(hwnd, "question");
        click(hwnd, area.right as isize / 2 + 146, area.bottom as isize / 2 + 50);
        let second = next(child, job);
        checks.check("with the same tabs and panes", saved_tabs(program) == tabs && tabs.contains("/usr/lib"));
        shot(second.1, "restarted");

        *release.lock().unwrap() = ("99.0.2", version(2));
        settings(second.1);
        click(second.1, automatic, 944);
        checks.soon("turning it on updates at once", || installed(2));
        checks.soon("the program from before is removed", || left() == 1);
        settings(second.1);
        click(second.1, 220 + 55, 16);
        shot(second.1, "menu");
        *release.lock().unwrap() = ("99.0.3", version(3));
        click(second.1, 320, 396);
        let third = until(|| !started(job).contains(&(second.0 as usize)) && !started(job).is_empty());
        checks.check("it starts again from the menu", third);
        checks.soon("and updates by itself", || installed(3));
        println!("{}", std::fs::read_to_string(Path::new(program).with_file_name("settings.txt")).unwrap_or_default());
        unsafe { TerminateJobObject(job, 0) };
        checks.finish();
    }

    fn machines(program: &str, shots: &str) {
        const QEMU: &str = "qemu-11.2.0-1-windows-amd64.zip";
        let checks = Checks::default();
        // The image of Debian stays there for the next time.
        let home = std::env::temp_dir().join("vm-e2e");
        std::fs::create_dir_all(&home).expect("a folder for the machine");
        unsafe { std::env::set_var("USERPROFILE", &home) };
        let [beside, qemu] = ["vm.exe", QEMU].map(|name| Path::new(program).with_file_name(name));
        let vm = |args: &[&str]| {
            let out = Command::new(&beside).args(args).output().expect("run vm.exe");
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let list = || vm(&["--json", "ls"]);
        // Clicks below count on an empty list; "e2e" is what a part of the test of vm leaves.
        ["drive", "e2e"].iter().for_each(|name| drop(vm(&["rm", name, "--yes"])));
        let version = vm(&["version"]);
        // They are only to be had from the releases now.
        let take = |path: &Path| {
            let data = std::fs::read(path).expect("there for the test");
            assert!(until(|| std::fs::remove_file(path).is_ok()), "somebody uses {}", path.display());
            data
        };
        let (new_vm, new_qemu) = (take(&beside), take(&qemu));
        for file in home.join(r".local\share\vm").read_dir().into_iter().flatten().flatten() {
            if file.file_name().to_string_lossy().starts_with("qemu-") {
                std::fs::remove_dir_all(file.path()).expect("no machine is on");
            }
        }
        let chosen = home.join(r".config\vm\settings.json");
        let _ = std::fs::remove_file(&chosen);
        let gate = Arc::new(Mutex::new(()));
        let offer = |gate: Arc<Mutex<()>>| {
            serve(VM_RELEASES, gate, move |path| match path.ends_with(QEMU) {
                true => new_qemu.clone(),
                false => released(path, "vm.exe", &version, &new_vm),
            })
        };

        let (mut child, _, hwnd, _) = start(program);
        let wait = |ms| sleep(Duration::from_millis(ms));
        let shot = |hwnd, name: &str| {
            wait(400);
            screenshot(hwnd, &format!("{shots}/{name}.ppm"));
        };
        let mut area: RECT = unsafe { zeroed() };
        unsafe { GetClientRect(hwnd, &mut area) };
        let (right, middle) = (area.right as isize, (area.right as isize / 2, area.bottom as isize / 2));
        let settings =
            || std::fs::read_to_string(Path::new(program).with_file_name("settings.txt")).unwrap_or_default();
        let read =
            |name: &str| std::fs::read_to_string(format!("{shots}/{name}")).unwrap_or_default().trim().to_string();
        // A machine takes longer to start than a shell.
        let slowly = |happened: &dyn Fn() -> bool| (0..8).any(|_| until(happened));
        let open = |line: &&str| line.starts_with("pane\tVM drive\t") && line.contains("\t/");
        let panes = |count: usize| slowly(&|| saved_tabs(program).lines().filter(open).count() == count);
        // In the menu, below WSL, PowerShell, the other shells and the SSH hosts.
        let others = other_shells().iter().filter(|(_, path, _)| path.exists()).count();
        let machines = 38 + 4 + 32 * (3 + others as isize) + 16;
        focus(hwnd);

        click(hwnd, 220 + 55, 16);
        shot(hwnd, "menu-without-machines");
        key(hwnd, '\x1b');
        chord(hwnd, &[VK_CONTROL], ',');
        post(hwnd, WM_MOUSEMOVE, 0, right - 180, 400);
        (0..7).for_each(|_| wheel(hwnd, -1));
        shot(hwnd, "settings");
        // The questions are in the middle of the window, over the terminal.
        let behind = color(hwnd, middle.0, middle.1);
        let asked = || until(|| color(hwnd, middle.0, middle.1) != behind);
        let answered = || until(|| color(hwnd, middle.0, middle.1) == behind);
        let turn_on = || click(hwnd, right - 180, 366);
        let on = || settings().contains("vms=true");
        turn_on();
        checks.check("it asks for vm.exe first", asked());
        shot(hwnd, "needs-vm");
        key(hwnd, '\x1b');
        checks.check("without it the machines stay off", answered() && !on());
        shot(hwnd, "still-off");
        turn_on();
        key(hwnd, '\n');
        answered();
        checks.check("it asks again when the download fails", asked());
        shot(hwnd, "vm-not-downloaded");
        checks.check("and nothing is turned on", !on() && !beside.exists());
        let closed = gate.lock().unwrap();
        offer(gate.clone());
        key(hwnd, '\n');
        answered();
        shot(hwnd, "downloading-vm");
        drop(closed);
        checks.soon("vm.exe is downloaded, and turns the machines on", || on() && beside.is_file());
        checks.check("then it asks for QEMU", asked());
        shot(hwnd, "needs-qemu");
        std::fs::write(format!("{shots}/qemu-other.zip"), "PK").unwrap();
        click(hwnd, middle.0 + 40, middle.1 + 50);
        slowly(&|| !asking(child.id()).1.is_null());
        choose_file(asking(child.id()), &format!("{shots}\\qemu-other.zip"));
        checks.check("another zip is refused", asked());
        shot(hwnd, "wrong-qemu");
        key(hwnd, '\x1b');
        checks.check("without QEMU the machines stay on", answered() && on());
        shot(hwnd, "settings-with-machines");
        let vm_settings = || std::fs::read_to_string(&chosen).unwrap_or_default();
        click(hwnd, right - 262, 442);
        checks.soon("vm.exe can be told not to update itself", || vm_settings().contains(r#""updatesOff": true"#));
        wait(600);
        shot(hwnd, "vm-does-not-update-itself");
        click(hwnd, right - 262, 442);
        checks.soon("and to do it again", || chosen.exists() && !vm_settings().contains("updatesOff"));
        click(hwnd, right - 95, 442);
        wait(1500);
        shot(hwnd, "vm-is-the-newest");
        let place = || color(hwnd, right - 330, 366);
        let settings_place = place();
        click(hwnd, right - 180, 558);
        checks.check("the settings lead to the machines", until(|| place() != settings_place));
        shot(hwnd, "machines-from-the-settings");
        click(hwnd, right - 328, 60);
        checks.check("and back to the same place", until(|| place() == settings_place));
        shot(hwnd, "back-in-the-settings");
        key(hwnd, '\x1b');

        click(hwnd, 220 + 55, 16);
        shot(hwnd, "menu");
        click(hwnd, 220 + 120, machines);
        shot(hwnd, "no-machines");
        click(hwnd, right - 180, 126);
        shot(hwnd, "names-of-a-new-machine");
        // Debian, the third button.
        click(hwnd, right - 80, 136);
        "drive\tme".chars().for_each(|c| key(hwnd, c));
        shot(hwnd, "new-machine");
        key(hwnd, '\n');
        checks.check("a machine needs QEMU", asked());
        shot(hwnd, "needs-qemu-again");
        let closed = gate.lock().unwrap();
        key(hwnd, '\n');
        wait(3000);
        shot(hwnd, "downloading-qemu");
        drop(closed);
        until(|| vm_settings().contains("qemu"));
        wait(1500);
        shot(hwnd, "starting");
        // The mirror can be ten times slower than usual.
        let made = (0..3).any(|_| panes(1));
        checks.check("a new machine has a shell", made);
        shot(hwnd, "started");
        if !made {
            println!("{}", list());
            vm(&["rm", "drive", "--yes"]);
            let _ = child.kill();
            return checks.finish();
        }
        line(hwnd, &format!("echo $(uname -n) $(id -un) >{}/host; cd /etc", in_wsl(shots)));
        checks.soon("which is in the machine, for the user with that name", || read("host") == "drive me");
        checks.check("with the system that was chosen", list().contains(r#""system":"debian""#));
        until(|| saved_tabs(program).contains("/etc"));
        chord(hwnd, &[VK_MENU], 'd');
        checks
            .check("a second pane is in the same folder", panes(2) && saved_tabs(program).matches("/etc").count() == 2);
        chord(hwnd, &[VK_CONTROL, VK_SHIFT], 'e');
        // Where the sixth to the ninth name are: what is said about an empty folder is above.
        checks.soon("its files are listed", || {
            let (w, h, pixels) = pixels(hwnd);
            let line = |y: isize| (y * h as isize / area.bottom as isize) as usize * w as usize * 4;
            let width = w as usize * 4;
            pixels[line(200)..line(290)].chunks(width).any(|row| row[..width / 8].chunks(4).any(|p| p[0] > 128))
        });
        shot(hwnd, "files-of-the-machine");
        chord(hwnd, &[VK_CONTROL, VK_SHIFT], 'e');

        line(hwnd, "python3 -m http.server 18380 >/dev/null 2>&1 &");
        wait(3000);
        // The first machine: what to do with it, the CPUs, its first port, and to add one.
        let (stop, more, less_cpus) = ((right - 180, 162), (right - 80, 162), (right - 235, 206));
        click(hwnd, more.0, more.1);
        wait(600);
        shot(hwnd, "details");
        click(hwnd, right - 200, 384);
        "18381:18380".chars().for_each(|c| key(hwnd, c));
        shot(hwnd, "new-port");
        key(hwnd, '\n');
        checks.soon("another port leads to the program", || std::net::TcpStream::connect("127.0.0.1:18381").is_ok());
        click(hwnd, less_cpus.0, less_cpus.1);
        shot(hwnd, "other-size");
        click(hwnd, right - 180, 346);
        checks.soon("the machine has another size later", || {
            let list = list();
            list.contains(r#""cpus":1"#) && list.contains(r#""resized":true"#)
        });
        wait(600);
        shot(hwnd, "resized");
        line(hwnd, "sleep 100");
        wait(300);
        click(hwnd, stop.0, stop.1);
        shot(hwnd, "asks-before-it-stops");
        key(hwnd, '\n');
        shot(hwnd, "stopping");
        checks.check("the machine can be switched off", slowly(&|| list().contains("stopped")));
        wait(600);
        shot(hwnd, "stopped");

        // As if the computer was switched off.
        let _ = child.kill();
        let _ = child.wait();
        // And as if the user has a vm.exe of their own.
        let own = Path::new(program).with_file_name("own");
        std::fs::create_dir_all(&own).unwrap();
        let own = own.join("vm.exe");
        std::fs::copy(&beside, &own).unwrap();
        let chosen = format!("vm_program={}\n", own.display());
        let text = settings().replace("vm_program=\n", &chosen);
        std::fs::write(Path::new(program).with_file_name("settings.txt"), text).unwrap();
        let (child, _, hwnd, _) = start(program);
        focus(hwnd);
        line(hwnd, &format!("echo $PWD $(nproc) >{}/restored", in_wsl(shots)));
        checks.check("a tab in a machine comes back, and starts it", slowly(&|| read("restored") == "/etc 1"));
        click(hwnd, 440 + 55, 16);
        shot(hwnd, "menu-with-a-machine");
        click(hwnd, 440 + 120, machines + 32);
        wait(600);
        click(hwnd, right - 180, 218);
        "other\tgames".chars().for_each(|c| key(hwnd, c));
        shot(hwnd, "a-user-that-linux-has");
        let form = || color(hwnd, right - 330, 640);
        let filled = form();
        key(hwnd, '\n');
        checks.check("the form is gone while the machine is made", until(|| form() != filled));
        checks.check("and is back, as it was, when that fails", until(|| form() == filled));
        shot(hwnd, "refused-user");
        key(hwnd, 'x');
        checks.check("any key closes that pane", until(|| !saved_tabs(program).contains("VM other")));
        click(hwnd, right - 95, 622);
        checks.check("the form can be cancelled", until(|| form() != filled));
        click(hwnd, more.0, more.1);
        wait(600);
        shot(hwnd, "again");
        // As an editor of Windows saves it.
        let script = format!("{shots}\\init it.sh");
        std::fs::write(&script, "pwd >ran-in\r\nexit 3\r\n").unwrap();
        click(hwnd, right - 180, 428);
        slowly(&|| !asking(child.id()).1.is_null());
        choose_file(asking(child.id()), &script);
        let ran = slowly(&|| read("ran-in") == in_wsl(shots));
        checks.check("an init script runs in a machine that is there, in its own folder", ran);
        let init = |state: &str| list().contains(&format!(r#""init":"{state}""#));
        checks.soon("one that fails is unfinished", || init("unfinished"));
        wait(1500);
        shot(hwnd, "init-script-failed");
        std::fs::write(&script, "sleep 4; echo again >ran-in\r\n").unwrap();
        click(hwnd, right - 180, 226);
        checks.soon("a click runs it again", || init("running"));
        wait(600);
        shot(hwnd, "init-script-runs-again");
        checks.check("without asking which one", slowly(&|| read("ran-in") == "again" && init("done")));
        wait(1500);
        shot(hwnd, "init-script-is-done");
        click(hwnd, right - 106, 466);
        shot(hwnd, "asks-before-it-deletes");
        key(hwnd, '\n');
        wait(2000);
        checks.check("Enter does not delete a machine", list().contains(r#""name":"drive""#));
        click(hwnd, middle.0 + 146, middle.1 + 50);
        checks.check("a click does", slowly(&|| list() == "[]"));
        shot(hwnd, "deleted");
        vm(&["rm", "drive", "--yes"]);
        key(hwnd, '\x1b');
        shot(hwnd, "ended-without-the-panel");
        checks.check("Esc closes the panel, not a pane that has ended", saved_tabs(program).contains("VM drive"));

        // Its panes have ended, and any key closes them.
        until(|| {
            key(hwnd, '\n');
            wait(200);
            !saved_tabs(program).contains("VM drive")
        });
        chord(hwnd, &[VK_CONTROL], ',');
        post(hwnd, WM_MOUSEMOVE, 0, right - 180, 400);
        (0..7).for_each(|_| wheel(hwnd, -1));
        shot(hwnd, "own-vm");
        checks.check("the vm.exe of the user is in use", settings().contains(&chosen));
        click(hwnd, right - 262, 404);
        checks.soon("and can be changed for the downloaded one", || settings().contains("vm_program=\n"));
        wait(600);
        shot(hwnd, "downloaded-vm");
        checks.check("one that is gone can be removed", until(|| std::fs::remove_file(&beside).is_ok()));
        key(hwnd, '\x1b');
        chord(hwnd, &[VK_CONTROL], ',');
        wait(600);
        shot(hwnd, "vm-is-gone");
        click(hwnd, 220 + 55, 16);
        click(hwnd, 220 + 120, machines);
        shot(hwnd, "machines-without-vm");
        key(hwnd, '\x1b');
        close(child, hwnd);
        checks.finish();
    }

    fn old_vm(program: &str, shots: &str) {
        let checks = Checks::default();
        let beside = |name: &str| Path::new(program).with_file_name(name);
        std::fs::copy(std::env::current_exe().expect("this program"), beside("vm.exe")).unwrap();
        std::fs::write(beside(VM_NEWER), "").unwrap();
        let settings = std::fs::read_to_string(beside("settings.txt")).unwrap();
        std::fs::write(beside("settings.txt"), settings + "vms=true\n").unwrap();

        let (child, _, hwnd, _) = start(program);
        let wait = |ms| sleep(Duration::from_millis(ms));
        let shot = |name: &str| {
            wait(400);
            screenshot(hwnd, &format!("{shots}/{name}.ppm"));
        };
        let mut area: RECT = unsafe { zeroed() };
        unsafe { GetClientRect(hwnd, &mut area) };
        let tabs = || saved_tabs(program).matches("tab\t").count();
        // What vm.exe was told to do, without the questions that change nothing.
        let told = || {
            let log = std::fs::read_to_string(beside(VM_LOG)).unwrap_or_default();
            let changes = |line: &&str| line.starts_with("new ") || line.starts_with("update");
            log.lines().filter(changes).map(String::from).collect::<Vec<_>>()
        };
        let make = || {
            std::fs::write(beside(VM_LOG), "").unwrap();
            click(hwnd, area.right as isize - 180, 126);
            wait(400);
            key(hwnd, '\n');
            until(|| told().len() == 2);
        };
        let others = other_shells().iter().filter(|(_, path, _)| path.exists()).count();
        focus(hwnd);
        click(hwnd, 220 + 55, 16);
        wait(400);
        click(hwnd, 220 + 120, 38 + 4 + 32 * (3 + others as isize) + 16);
        wait(600);

        make();
        shot("updating-vm");
        checks.soon("a vm.exe that is too old is updated, and then makes the machine", || told().len() == 3);
        let all = told();
        let same = all.len() == 3 && all[1] == "update" && all[0] == all[2] && all[0].contains(" --os ubuntu ");
        checks.check("the machine is what the user wanted", same);
        shot("made-after-the-update");
        key(hwnd, 'x');
        wait(600);
        checks.check("in the same pane, which has not ended", tabs() == 2);
        chord(hwnd, &[VK_CONTROL, VK_SHIFT], 'w');
        wait(600);
        key(hwnd, '\n');
        checks.soon("and can be closed", || tabs() == 1);

        std::fs::remove_file(beside(VM_UPDATED)).unwrap_or_default();
        make();
        wait(4000);
        checks.check("it is not tried again when there is no newer vm.exe", told().len() == 2);
        shot("no-newer-vm");
        checks.check("the pane stays, to say that", tabs() == 2);
        key(hwnd, '\n');
        checks.soon("and any key closes it", || tabs() == 1);
        close(child, hwnd);
        checks.finish();
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    /// Start again on a desktop that nobody sees, where the user is not in the way and the windows are not in theirs.
    fn move_to_another_desktop(args: &[String]) -> ! {
        let name = format!("VDITerm {}", std::process::id());
        let this = std::env::current_exe().expect("this program");
        let quoted: String = args[1..].iter().map(|arg| format!(" \"{arg}\"")).collect();
        let (mut command, mut place) = (wide(&format!("\"{}\"{quoted}", this.display())), wide(&name));
        let mut code = 1;
        unsafe {
            std::env::set_var(MOVED, "1");
            const ALL: u32 = 0x1000_0000;
            let desktop = CreateDesktopW(place.as_ptr(), null_mut(), null_mut(), 0, ALL, null_mut());
            assert!(!desktop.is_null(), "no desktop");
            let start = STARTUPINFOW {
                cb: size_of::<STARTUPINFOW>() as u32,
                lpDesktop: place.as_mut_ptr(),
                ..Default::default()
            };
            let mut new = PROCESS_INFORMATION::default();
            let (line, null) = (command.as_mut_ptr(), null_mut());
            CreateProcessW(null_mut(), line, null_mut(), null_mut(), 1, 0, null, null_mut(), &start, &mut new);
            let longest = if args.get(3).is_some_and(|what| what == "machines") { 900_000 } else { 170_000 };
            WaitForSingleObject(new.hProcess, longest + soaking(args).unwrap_or(0) as u32 * 60_000);
            GetExitCodeProcess(new.hProcess, &mut code);
            CloseDesktop(desktop);
        }
        std::process::exit(code as i32)
    }

    pub fn run() {
        if std::env::current_exe().is_ok_and(|program| !program.ends_with("drive.exe")) {
            return pretend();
        }
        let args: Vec<String> = std::env::args().collect();
        if std::env::var(MOVED).is_err() {
            move_to_another_desktop(&args);
        }
        let settings = Path::new(&args[1]).with_file_name("settings.txt");
        assert!(!settings.exists(), "{} would be changed", settings.display());
        let shell = std::env::var("DRIVE_SHELL").unwrap_or("WSL".into());
        std::fs::write(&settings, format!("update=false\npadding=0\nshell={shell}\n"))
            .expect("no updates while testing");
        let group = match args.get(3).map_or("", String::as_str) {
            "features" => Some(features as fn(&str, &str)),
            "copying" => Some(copying as _),
            "two-windows" => Some(two_windows as _),
            "panes" => Some(panes as _),
            "folding" => Some(folding as _),
            "closing" => Some(closing as _),
            "files" => Some(files as _),
            "saving" => Some(saving as _),
            "shells" => Some(shells as _),
            "updating" => Some(updating as _),
            "machines" => Some(machines as _),
            "old-vm" => Some(old_vm as _),
            _ => None,
        };
        if let Some(group) = group {
            return group(&args[1], &args[2]);
        }
        if let Some(minutes) = soaking(&args) {
            return soak(&args[1], &args[2], minutes);
        }
        if let Some(group) = args.get(3).filter(|command| command.starts_with("stress-")) {
            return stress(&args[1], &args[2], group);
        }
        let (child, job, hwnd, user_window) = start(&args[1]);
        let process = child.as_raw_handle() as HANDLE;

        let memory = |when: &str| {
            let mut used = PROCESS_MEMORY_COUNTERS::default();
            unsafe { K32GetProcessMemoryInfo(process, &mut used, size_of_val(&used) as u32) };
            println!("memory {when}: {} MB", used.PagefileUsage >> 20);
        };
        memory("at the start");
        let measure = |name: &str, work: &dyn Fn()| {
            let (before, start) = (cycles(process, job), unsafe { _rdtsc() });
            work();
            let (after, time) = (cycles(process, job), unsafe { _rdtsc() } - start);
            let percent = |a: u64, b: u64| b.saturating_sub(a) as f64 / time as f64 * 100.0;
            println!("{name:<22} app {:6.2}%   all {:6.2}%", percent(before.0, after.0), percent(before.1, after.1));
            screenshot(hwnd, &format!("{}/{}.ppm", args[2], name.replace(' ', "-")));
        };
        let typing = || {
            "the quick brown fox jumps over the lazy dog ".chars().cycle().take(50).for_each(|c| {
                key(hwnd, c);
                sleep(Duration::from_millis(65));
            })
        };
        let quick = args.len() > 4;
        if !quick {
            measure("idle shell", &|| sleep(Duration::from_secs(3)));
            measure("typing in shell", &typing);
            line(hwnd, "");
            measure("printing 200k lines", &|| {
                line(hwnd, "seq 200000");
                sleep(Duration::from_secs(4));
            });
            memory("with 100,000 lines");
        }
        if let Some(command) = args.get(3) {
            line(hwnd, command);
            sleep(Duration::from_secs(8));
            measure("idle program", &|| sleep(Duration::from_secs(3)));
            measure("typing in program", &typing);
        }
        if !quick {
            click(hwnd, 220 + 55, 16);
            sleep(Duration::from_millis(300));
            unsafe { PostMessageW(hwnd, WM_MOUSEMOVE, 0, 90 << 16 | 320) };
            sleep(Duration::from_millis(300));
            measure("menu", &|| sleep(Duration::from_millis(300)));
            click(hwnd, 320, 90);
            sleep(Duration::from_secs(4));
            measure("typing in PowerShell", &typing);
            chord(hwnd, &[VK_CONTROL], '1');
            sleep(Duration::from_millis(500));
            measure("back in first tab", &|| sleep(Duration::from_millis(500)));
            click(hwnd, 440 - 18, 16);
            sleep(Duration::from_millis(500));
            measure("PowerShell tab closed", &|| sleep(Duration::from_millis(500)));
        }
        click(hwnd, 220 + 20, 16);
        sleep(Duration::from_secs(3));
        line(hwnd, "seq 300;cat git/VDITerm/examples/sample.txt");
        sleep(Duration::from_secs(1));
        measure("Chinese text", &|| sleep(Duration::from_millis(300)));

        chord(hwnd, &[VK_CONTROL, VK_SHIFT], 'f');
        "29".chars().for_each(|c| key(hwnd, c));
        key(hwnd, '\n');
        sleep(Duration::from_millis(100));
        measure("find", &|| sleep(Duration::from_millis(300)));
        chord(hwnd, &[], '\x1b');

        let mut area: RECT = unsafe { zeroed() };
        unsafe { GetClientRect(hwnd, &mut area) };
        let right = area.right as isize;
        chord(hwnd, &[VK_CONTROL], ',');
        sleep(Duration::from_millis(500));
        measure("settings", &|| sleep(Duration::from_millis(300)));
        measure("mouse on settings", &|| {
            (0..60).for_each(|i| {
                unsafe { PostMessageW(hwnd, WM_MOUSEMOVE, 0, (500 + i * 4) << 16 | (right - 180)) };
                sleep(Duration::from_millis(16));
            })
        });
        (0..3).for_each(|_| click(hwnd, right - 52, 138));
        click(hwnd, right - 98, 366);
        click(hwnd, right - 180, 632);
        click(hwnd, right - 180, 670);
        sleep(Duration::from_millis(500));
        measure("settings changed", &|| sleep(Duration::from_millis(300)));
        for more in [203, 203, 40] {
            click(hwnd, right - more, 214);
        }
        sleep(Duration::from_millis(500));
        measure("more space", &|| sleep(Duration::from_millis(300)));
        for less in [320, 320, 157] {
            click(hwnd, right - less, 214);
        }
        (0..3).for_each(|_| click(hwnd, right - 308, 138));
        click(hwnd, right - 262, 366);
        click(hwnd, right - 180, 632);
        click(hwnd, right - 262, 708);
        sleep(Duration::from_millis(300));
        memory("with 10,000 lines");
        click(hwnd, right - 262, 746);
        // Give "split right" other keys, which are used below.
        unsafe { PostMessageW(hwnd, WM_MOUSEWHEEL, (-240i32 << 16) as usize, 0) };
        sleep(Duration::from_millis(200));
        click(hwnd, right - 180, 1104 + 122 - 200);
        chord(hwnd, &[VK_CONTROL, VK_MENU], 'q');
        sleep(Duration::from_millis(200));
        unsafe { PostMessageW(hwnd, WM_MOUSEWHEEL, (-120i32 << 16) as usize, 0) };
        sleep(Duration::from_millis(200));
        measure("shortcuts", &|| sleep(Duration::from_millis(300)));
        chord(hwnd, &[], '\x1b');
        sleep(Duration::from_millis(500));

        chord(hwnd, &[VK_CONTROL, VK_MENU], 'q');
        sleep(Duration::from_secs(3));
        line(hwnd, "seq 60");
        chord(hwnd, &[VK_MENU, VK_SHIFT], 'd');
        sleep(Duration::from_secs(3));
        let mouse = |message: u32, held: usize, x: isize| {
            unsafe { PostMessageW(hwnd, message, held, 400 << 16 | x) };
            sleep(Duration::from_millis(16));
        };
        mouse(WM_MOUSEMOVE, 0, right / 2);
        mouse(WM_LBUTTONDOWN, 1, right / 2);
        measure("dragging a divider", &|| (1..=60).for_each(|i| mouse(WM_MOUSEMOVE, 1, right / 2 - i * 6)));
        mouse(WM_LBUTTONUP, 0, right / 2 - 360);
        sleep(Duration::from_millis(500));
        line(hwnd, "clear;tput cols;seq -s ' ' 99");
        measure("typing in a pane", &typing);
        chord(hwnd, &[VK_CONTROL], 'w');
        sleep(Duration::from_millis(200));
        measure("last word deleted", &|| sleep(Duration::from_millis(300)));

        chord(hwnd, &[VK_MENU, VK_SHIFT], 'w');
        sleep(Duration::from_millis(500));
        click(hwnd, 100, 300);
        key(hwnd, 'x');
        sleep(Duration::from_millis(200));
        measure("pane closed", &|| sleep(Duration::from_millis(300)));
        // The whole tab, with both panes that are left.
        chord(hwnd, &[VK_CONTROL, VK_SHIFT], 'w');
        sleep(Duration::from_millis(500));
        // The middle button of the window.
        click(hwnd, right - 69, 16);
        sleep(Duration::from_millis(200));
        unsafe {
            SetWindowPos(hwnd, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            SetForegroundWindow(user_window);
        }
        sleep(Duration::from_secs(1));
        measure("smaller window", &|| sleep(Duration::from_millis(300)));
        unsafe { PostMessageW(hwnd, WM_MOUSEWHEEL, 120 << 16, 0) };
        // The button stays down, because letting go would replace the user's clipboard.
        let at = |x: isize, y: isize| y << 16 | x;
        unsafe {
            PostMessageW(hwnd, WM_MOUSEMOVE, 0, at(50, 300));
            PostMessageW(hwnd, WM_LBUTTONDOWN, 1, at(50, 300));
            PostMessageW(hwnd, WM_MOUSEMOVE, 1, at(20, 340));
        }
        sleep(Duration::from_millis(300));
        measure("scrolled and selected", &|| sleep(Duration::from_millis(300)));
        unsafe { ShowWindow(hwnd, SW_MINIMIZE) };
        key(hwnd, 'x');
        measure("minimized", &|| sleep(Duration::from_secs(1)));
        memory("at the end");
        close(child, hwnd);
    }
}

//! Bot Console, the program people double-click on Windows. It runs the console without a window, opens its page, and sits by
//! the clock for as long as that runs, so there's always something to see and a way to quit.
//!
//! Everything it keeps is in the folder "data" next to it, so the folder can be moved as a whole, for instance on a USB stick.

use std::cell::Cell;
use std::fs::{self, File, TryLockError};
use std::os::windows::io::IntoRawHandle;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use tokio::sync::Notify;
use tokio::time::sleep;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::Console::{STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIN_BALLOONUSERCLICK, NOTIFYICONDATAW, Shell_NotifyIconW,
    ShellExecuteW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::console::{self, Console, Paths, Setup};

const NAME: &str = "Bot Console";
/// Next to those of a console started by hand, so both can run.
const PORTS: std::ops::RangeInclusive<u16> = 8450..=8454;
/// With no bots, and no window for so long, there's nothing left to do. The first window gets more time to open.
const LINGER: Duration = Duration::from_secs(8);
const FIRST_WINDOW: Duration = Duration::from_secs(60);
/// How long another copy that's just starting or closing gets.
const PATIENCE: Duration = Duration::from_secs(8);
/// Windows gives programs about 5 seconds when it shuts down.
const SHUTDOWN: Duration = Duration::from_millis(4500);

/// The icon in the program's own file, the timer, and what the icon by the clock sends us.
const OWN_ICON: u16 = 1;
const TIMER: usize = 1;
const FROM_ICON: u32 = WM_APP + 1;
const OPEN: usize = 1;
const QUIT: usize = 2;

pub fn open() {
    if let Err(why) = start() {
        say(&why, MB_ICONINFORMATION);
    }
}

/// What the console and the icon by the clock tell each other.
#[derive(Default)]
struct Shared {
    bots: AtomicUsize,
    windows: AtomicUsize,
    quit: Notify,
}

fn start() -> Result<(), String> {
    let program = std::env::current_exe().map_err(|e| e.to_string())?;
    let here = program.parent().unwrap_or(Path::new("."));
    let data = here.join("data");
    let no_room = |_| {
        let here = here.display();
        format!(
            "Bot Console can't save anything in its folder:\n{here}\n\nUnpack the whole zip first, or move the folder somewhere of your own, such as Documents, and start it from there."
        )
    };
    fs::create_dir_all(data.join("bots")).map_err(no_room)?;
    let running = data.join("running.json");
    // Once per folder: a second double-click only opens the window again.
    let lock = File::create(data.join("lock")).map_err(no_room)?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return show_other(&running),
        Err(TryLockError::Error(e)) => return Err(no_room(e)),
    }
    _ = fs::remove_file(&running);
    keep_log(&data).map_err(no_room)?;
    crate::start_up();

    let shared = Arc::new(Shared::default());
    let (begun, ports) = mpsc::channel();
    let console = thread::spawn({
        let shared = shared.clone();
        let paths = Paths { config: data.join("settings.json"), bots: data.join("bots"), sign_in: data.join("sign-in") };
        let setup = Setup { paths, ports: PORTS, fixed: None, hosts: Vec::new() };
        move || {
            console::run(setup, |console, port| {
                tokio::task::spawn_local(look_after(console.clone(), shared));
                _ = begun.send(port);
            })
        }
    });
    let Ok(port) = ports.recv() else { return ending(console) };
    fs::write(&running, serde_json::json!({ "port": port }).to_string()).map_err(no_room)?;
    open_window(port);
    let end = Tray::run(port, shared, console);
    _ = fs::remove_file(&running);
    end
}

/// How the console ended.
fn ending(console: JoinHandle<Result<(), String>>) -> Result<(), String> {
    console.join().unwrap_or_else(|_| Err("Bot Console stopped by itself.".into())).map_err(|why| {
        println!("{why}");
        format!("{why}\n\nThe file data\\console.log may say more.")
    })
}

/// This program has no window to write to, so what the console says goes to a file. The one before is kept, too.
fn keep_log(data: &Path) -> std::io::Result<()> {
    let file = data.join("console.log");
    _ = fs::rename(&file, data.join("console-before.log"));
    let file = File::create(file)?.into_raw_handle();
    // SAFETY: the handle is ours, and stays open until the program ends.
    unsafe {
        SetStdHandle(STD_OUTPUT_HANDLE, file);
        SetStdHandle(STD_ERROR_HANDLE, file);
    }
    Ok(())
}

/// Opens the window of the copy that's running already.
fn show_other(running: &Path) -> Result<(), String> {
    let until = Instant::now() + PATIENCE;
    while Instant::now() < until {
        let port = fs::read(running).ok().and_then(|text| serde_json::from_slice::<serde_json::Value>(&text).ok()?["port"].as_u64());
        if let Some(port) = port {
            open_window(port as u16);
            return Ok(());
        }
        thread::sleep(Duration::from_millis(200));
    }
    Err("Bot Console is busy starting or closing. Try again in a moment.".into())
}

/// Keeps the icon by the clock informed, and ends the console when it's told to or there's nothing left to do.
async fn look_after(console: Rc<Console>, shared: Arc<Shared>) {
    let mut linger_until = Instant::now() + FIRST_WINDOW;
    loop {
        tokio::select! {
            () = shared.quit.notified() => {
                console.log("Closing.");
                return console.close().await;
            }
            () = sleep(Duration::from_secs(1)) => {}
        }
        let (bots, windows) = console.in_use();
        shared.bots.store(bots, Relaxed);
        shared.windows.store(windows, Relaxed);
        if bots + windows > 0 {
            linger_until = Instant::now() + LINGER;
        } else if Instant::now() > linger_until {
            console.log("The window was closed and no bots are running.");
            return console.close().await;
        }
    }
}

// ---- Windows ----

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Copies a text into a field of a fixed size, cut off if need be.
fn put<const N: usize>(field: &mut [u16; N], text: &str) {
    let text: Vec<u16> = text.encode_utf16().take(N - 1).collect();
    field[..text.len()].copy_from_slice(&text);
    field[text.len()..].fill(0);
}

fn say(text: &str, how: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    // SAFETY: both texts end with a zero and outlive the call.
    unsafe { MessageBoxW(null_mut(), wide(text).as_ptr(), wide(NAME).as_ptr(), how | MB_SETFOREGROUND) }
}

/// Has Windows start a program, or open an address with the usual one.
fn execute(what: &str, with: Option<&str>) -> bool {
    let with = with.map(wide);
    // SAFETY: the texts end with a zero and outlive the call.
    let result =
        unsafe { ShellExecuteW(null_mut(), null(), wide(what).as_ptr(), with.as_ref().map_or(null(), |w| w.as_ptr()), null(), SW_SHOWNORMAL) };
    // It isn't really a handle. Numbers up to 32 are errors.
    result as usize > 32
}

/// Edge can show a page like a program of its own. Without Edge it opens in the usual browser.
fn open_window(port: u16) {
    // For tests.
    if std::env::var_os("BOTCONSOLE_NO_WINDOW").is_some() {
        return;
    }
    let url = format!("http://localhost:{port}/");
    if !execute("msedge.exe", Some(&format!("--app={url} --window-size=1280,900"))) && !execute(&url, None) {
        say(&format!("Open this address in your browser:\n{url}"), MB_ICONINFORMATION);
    }
}

/// The icon by the clock.
struct Tray {
    window: HWND,
    port: u16,
    shared: Arc<Shared>,
    console: Cell<Option<JoinHandle<Result<(), String>>>>,
    /// What Windows sends when the bar with the clock is new, after a crash of the Explorer: the icon has to go there again.
    bar_is_new: u32,
    shown: Cell<Option<usize>>,
    had_window: Cell<bool>,
    was_told: Cell<bool>,
    is_asking: Cell<bool>,
}

thread_local! {
    /// Windows calls us back without telling us for whom.
    static TRAY: Cell<Option<Rc<Tray>>> = const { Cell::new(None) };
}

fn tray() -> Option<Rc<Tray>> {
    let tray = TRAY.take();
    TRAY.set(tray.clone());
    tray
}

/// Everything Windows has to say to our window, which nobody ever sees.
unsafe extern "system" fn on_message(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match tray().filter(|t| t.window == window).and_then(|t| t.on(message, w, l)) {
        Some(answer) => answer,
        // SAFETY: passes on what we were given.
        None => unsafe { DefWindowProcW(window, message, w, l) },
    }
}

impl Tray {
    /// Shows the icon until the console has ended.
    fn run(port: u16, shared: Arc<Shared>, console: JoinHandle<Result<(), String>>) -> Result<(), String> {
        let class = wide("BotConsole");
        // SAFETY: plain calls with texts that end with a zero and structures filled in as they should be, all on this thread.
        unsafe {
            let program = GetModuleHandleW(null());
            RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(on_message), hInstance: program, lpszClassName: class.as_ptr(), ..std::mem::zeroed() });
            let window = CreateWindowExW(0, class.as_ptr(), wide(NAME).as_ptr(), 0, 0, 0, 0, 0, null_mut(), null_mut(), program, null());
            let tray = Rc::new(Tray {
                window,
                port,
                shared,
                console: Cell::new(Some(console)),
                bar_is_new: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
                shown: Cell::default(),
                had_window: Cell::default(),
                was_told: Cell::default(),
                is_asking: Cell::default(),
            });
            TRAY.set(Some(tray.clone()));
            tray.show(NIM_ADD, None);
            SetTimer(window, TIMER, 500, None);
            let mut message = std::mem::zeroed();
            while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                DispatchMessageW(&message);
            }
            tray.show(NIM_DELETE, None);
            tray.console.take().map_or(Ok(()), ending)
        }
    }

    /// None: it's for Windows to deal with.
    fn on(&self, message: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match message {
            WM_TIMER => self.look(),
            FROM_ICON => match l as u32 & 0xffff {
                WM_LBUTTONUP | NIN_BALLOONUSERCLICK => open_window(self.port),
                WM_RBUTTONUP | WM_CONTEXTMENU => self.show_menu(),
                _ => {}
            },
            // Windows is shutting down: the bots say goodbye to the server first.
            WM_ENDSESSION if w != 0 => {
                self.shared.quit.notify_one();
                let until = Instant::now() + SHUTDOWN;
                while Instant::now() < until && !self.is_over() {
                    thread::sleep(Duration::from_millis(50));
                }
            }
            new if new == self.bar_is_new => self.show(NIM_ADD, None),
            _ => return None,
        }
        Some(0)
    }

    fn is_over(&self) -> bool {
        let console = self.console.take();
        let is_over = console.as_ref().is_none_or(|c| c.is_finished());
        self.console.set(console);
        is_over
    }

    fn look(&self) {
        if self.is_over() {
            // SAFETY: a plain call.
            unsafe { PostQuitMessage(0) };
            return;
        }
        let (bots, windows) = (self.shared.bots.load(Relaxed), self.shared.windows.load(Relaxed));
        if self.shown.replace(Some(bots)) != Some(bots) {
            self.show(NIM_MODIFY, None);
        }
        if self.had_window.replace(windows > 0) && windows == 0 && bots > 0 && !self.was_told.replace(true) {
            self.show(NIM_MODIFY, Some("Click this icon by the clock to open Bot Console again. Right-click it to quit."));
        }
    }

    /// Changes the icon, and says something next to it if there's something to say.
    fn show(&self, how: u32, text: Option<&str>) {
        // SAFETY: an empty structure is a valid one, and Windows copies what we fill in.
        unsafe {
            let mut icon: NOTIFYICONDATAW = std::mem::zeroed();
            icon.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            icon.hWnd = self.window;
            icon.uID = 1;
            icon.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
            icon.uCallbackMessage = FROM_ICON;
            let (wide, high) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
            icon.hIcon = LoadImageW(GetModuleHandleW(null()), usize::from(OWN_ICON) as *const u16, IMAGE_ICON, wide, high, LR_SHARED).cast();
            let tip = match self.shared.bots.load(Relaxed) {
                0 => NAME.into(),
                1 => format!("{NAME}: 1 bot running"),
                n => format!("{NAME}: {n} bots running"),
            };
            put(&mut icon.szTip, &tip);
            if let Some(text) = text {
                icon.uFlags |= NIF_INFO;
                icon.dwInfoFlags = NIIF_INFO;
                put(&mut icon.szInfoTitle, "Your bots are still playing");
                put(&mut icon.szInfo, text);
            }
            Shell_NotifyIconW(how, &icon);
        }
    }

    fn show_menu(&self) {
        // SAFETY: plain calls; the texts end with a zero and outlive them.
        let chosen = unsafe {
            let menu = CreatePopupMenu();
            AppendMenuW(menu, MF_STRING, OPEN, wide("Open Bot Console").as_ptr());
            AppendMenuW(menu, MF_STRING, QUIT, wide("Quit…").as_ptr());
            SetMenuDefaultItem(menu, OPEN as u32, 0);
            let mut at = POINT::default();
            GetCursorPos(&mut at);
            // Without this, a click elsewhere wouldn't close the menu.
            SetForegroundWindow(self.window);
            let chosen = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY, at.x, at.y, 0, self.window, null());
            DestroyMenu(menu);
            chosen as usize
        };
        match chosen {
            OPEN => open_window(self.port),
            QUIT => self.quit(),
            _ => {}
        }
    }

    fn quit(&self) {
        if self.is_asking.replace(true) {
            return;
        }
        let bots = self.shared.bots.load(Relaxed);
        let who = if bots == 1 {
            "A bot is playing. It leaves the server now, and comes".into()
        } else {
            format!("{bots} bots are playing. They leave the server now, and come")
        };
        let text = format!("{who} back when you start Bot Console again.\n\nQuit?");
        if bots == 0 || say(&text, MB_OKCANCEL | MB_ICONQUESTION) == IDOK {
            self.shared.quit.notify_one();
        }
        self.is_asking.set(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_fits_its_field() {
        let mut field = [7u16; 4];
        put(&mut field, "Robot");
        assert_eq!(field, [82, 111, 98, 0]);
        put(&mut field, "R");
        assert_eq!(field, [82, 0, 0, 0]);
    }
}

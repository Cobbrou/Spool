//! The installed games on Windows, and the `games` thread that follows the
//! foreground window (`SetWinEventHook`, ADR-0009).

use std::cell::RefCell;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use tracing::{debug, info, warn};
use windows::Win32::Foundation::{
    ERROR_INSUFFICIENT_BUFFER, HANDLE, HWND, LPARAM, WAIT_TIMEOUT, WPARAM,
};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_SZ, RegCloseKey,
    RegEnumKeyExW, RegGetValueW, RegOpenKeyExW,
};
use windows::Win32::System::Threading::{
    GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW, WaitForSingleObject,
};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EVENT_SYSTEM_FOREGROUND, EnumChildWindows, GetForegroundWindow, GetMessageW,
    GetWindowThreadProcessId, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS, WM_QUIT, WM_USER,
};
use windows::core::{BOOL, HSTRING, Owned, PWSTR};

use crate::{Catalog, Game, Installed, Rules, epic_games, steam_games};

/// A process that is not a known game triggers a background launcher rescan at
/// most this often so a newly installed game is picked up without stalling the
/// foreground hook.
const RESCAN_AFTER: Duration = Duration::from_secs(10 * 60);

/// The Steam installation directory from the Windows registry, if installed.
pub fn steam_dir() -> Option<PathBuf> {
    text(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath").map(PathBuf::from)
}

/// The games installed by Steam, Epic, GOG and Battle.net.
pub fn installed_games() -> Vec<Installed> {
    let mut games = Vec::new();
    if let Some(steam) = steam_dir() {
        games.extend(steam_games(&steam));
    }
    if let Some(data) = std::env::var_os("ProgramData") {
        let manifests = PathBuf::from(data).join(r"Epic\EpicGamesLauncher\Data\Manifests");
        games.extend(epic_games(&manifests));
    }
    const GOG: &str = r"SOFTWARE\WOW6432Node\GOG.com\Games";
    for id in subkeys(HKEY_LOCAL_MACHINE, GOG) {
        let key = format!(r"{GOG}\{id}");
        if let (Some(name), Some(dir)) = (
            text(HKEY_LOCAL_MACHINE, &key, "gameName"),
            text(HKEY_LOCAL_MACHINE, &key, "path"),
        ) {
            games.push(installed(name, dir));
        }
    }
    // Battle.net keeps no list of its own: its games' uninstall entries.
    const UNINSTALL: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";
    for id in subkeys(HKEY_LOCAL_MACHINE, UNINSTALL) {
        let key = format!(r"{UNINSTALL}\{id}");
        if text(HKEY_LOCAL_MACHINE, &key, "Publisher").as_deref() != Some("Blizzard Entertainment")
        {
            continue;
        }
        if let (Some(name), Some(dir)) = (
            text(HKEY_LOCAL_MACHINE, &key, "DisplayName"),
            text(HKEY_LOCAL_MACHINE, &key, "InstallLocation"),
        ) && name != "Battle.net"
        {
            games.push(installed(name, dir));
        }
    }
    games
}

fn installed(name: String, dir: String) -> Installed {
    Installed {
        name,
        dir: dir.into(),
        steam_app_id: None,
    }
}

/// Follows the game the user plays: the last known game to take the
/// foreground, while its process runs. Alt-Tab to a chat keeps it.
pub struct Detector {
    playing: Arc<Mutex<Option<Playing>>>,
    /// True while an excluded application (GAME-05) is in the foreground.
    excluded: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    thread_id: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
}

struct Playing {
    game: Game,
    process: Process,
}

impl Detector {
    /// Starts the `games` thread, which reads the installed games then
    /// follows the foreground window until the process ends.
    pub fn start(rules: Rules) -> io::Result<Self> {
        Self::start_notifying(rules, || {})
    }

    /// Like [`Self::start`], calling `on_change` on the `games` thread
    /// whenever the detected game starts, changes or ends.
    pub fn start_notifying(
        rules: Rules,
        on_change: impl Fn() + Send + 'static,
    ) -> io::Result<Self> {
        let playing = Arc::default();
        let excluded = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_id = Arc::new(AtomicU32::new(0));
        let (shared_playing, shared_excluded, shared_stop, shared_tid) = (
            Arc::clone(&playing),
            Arc::clone(&excluded),
            Arc::clone(&stop),
            Arc::clone(&thread_id),
        );
        let thread = thread::Builder::new().name("games".into()).spawn(move || {
            watch(
                rules,
                shared_playing,
                shared_excluded,
                shared_stop,
                shared_tid,
                Box::new(on_change),
            )
        })?;
        Ok(Self {
            playing,
            excluded,
            stop,
            thread_id,
            thread: Some(thread),
        })
    }

    /// The game being played, if any.
    pub fn current(&self) -> Option<Game> {
        let mut playing = lock(&self.playing);
        end_if_closed(&mut playing);
        playing.as_ref().map(|playing| playing.game.clone())
    }

    /// Shared flag set to `true` while an excluded application is in the
    /// foreground (GAME-05): cheap to poll from the capture loop.
    pub fn excluded(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.excluded)
    }

    /// Whether an excluded application is currently in the foreground.
    pub fn is_excluded_foreground(&self) -> bool {
        self.excluded.load(Ordering::Relaxed)
    }
}

impl Drop for Detector {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let tid = self.thread_id.load(Ordering::Acquire);
        if tid != 0 {
            // SAFETY: `tid` is the Win32 thread ID of our `games` thread,
            // published only after its message queue was created.
            let _ = unsafe { PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0)) };
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn end_if_closed(playing: &mut Option<Playing>) -> bool {
    if let Some(ended) = playing.take_if(|playing| !playing.process.running()) {
        info!("game ended: {}", ended.game.name);
        return true;
    }
    false
}

/// What the foreground hook needs, owned by the `games` thread.
struct Watch {
    rules: Rules,
    catalog: Catalog,
    scanned: Instant,
    playing: Arc<Mutex<Option<Playing>>>,
    excluded: Arc<AtomicBool>,
    on_change: Box<dyn Fn() + Send>,
    pending_catalog: Arc<Mutex<Option<Catalog>>>,
    rescanning: Arc<AtomicBool>,
}

impl Watch {
    fn apply_pending_catalog(&mut self) {
        if let Ok(mut pending) = self.pending_catalog.try_lock()
            && let Some(catalog) = pending.take()
        {
            self.catalog = catalog;
        }
    }

    fn trigger_background_scan(&mut self) {
        if self.rescanning.swap(true, Ordering::AcqRel) {
            return;
        }
        self.scanned = Instant::now();
        let rules = self.rules.clone();
        let pending = Arc::clone(&self.pending_catalog);
        let rescanning = Arc::clone(&self.rescanning);
        if thread::Builder::new()
            .name("games-rescan".into())
            .spawn(move || {
                let catalog = scan(&rules);
                *lock(&pending) = Some(catalog);
                rescanning.store(false, Ordering::Release);
            })
            .is_err()
        {
            self.rescanning.store(false, Ordering::Release);
        }
    }
}

fn scan(rules: &Rules) -> Catalog {
    let since = Instant::now();
    let catalog = Catalog::with_rules(installed_games(), rules);
    debug!(
        "{} installed games found in {} ms",
        catalog.len(),
        since.elapsed().as_millis()
    );
    catalog
}

thread_local! {
    /// The hook is a plain function: it finds its state here.
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

/// The `games` thread.
fn watch(
    rules: Rules,
    playing: Arc<Mutex<Option<Playing>>>,
    excluded: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    thread_id: Arc<AtomicU32>,
    on_change: Box<dyn Fn() + Send>,
) {
    let catalog = scan(&rules);
    if stop.load(Ordering::Acquire) {
        return;
    }
    info!(
        "game detection on: {} installed games, {} custom, {} excluded",
        catalog.len(),
        rules.custom.len(),
        rules.exclude.len()
    );
    WATCH.set(Some(Watch {
        rules,
        catalog,
        scanned: Instant::now(),
        playing,
        excluded,
        on_change,
        pending_catalog: Arc::new(Mutex::new(None)),
        rescanning: Arc::new(AtomicBool::new(false)),
    }));
    // Force creation of this thread's message queue before publishing its ID
    // so `Detector::drop` can always wake it with `PostThreadMessageW(WM_QUIT)`.
    let mut msg = MSG::default();
    // SAFETY: `msg` is a valid out-pointer; `PeekMessageW` with `PM_NOREMOVE`
    // creates the thread's message queue without consuming any message.
    let _ = unsafe { PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE) };
    // SAFETY: `GetCurrentThreadId` has no preconditions.
    thread_id.store(unsafe { GetCurrentThreadId() }, Ordering::Release);
    if stop.load(Ordering::Acquire) {
        WATCH.set(None);
        return;
    }
    // A game already in front when Spool starts.
    // SAFETY: no precondition.
    on_foreground(unsafe { GetForegroundWindow() });
    // SAFETY: an out-of-context hook calls `foreground` on this thread, from
    // the message loop below; unhooked before the thread exits.
    let hook = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(foreground),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    };
    if hook.is_invalid() {
        warn!("cannot follow the foreground window: no game detection");
        WATCH.set(None);
        return;
    }
    // SAFETY: `msg` is a valid MSG for the call; 0 means WM_QUIT, -1 an error.
    while !stop.load(Ordering::Acquire) && unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        // SAFETY: `msg` was just filled by GetMessageW.
        unsafe { DispatchMessageW(&msg) };
    }
    // SAFETY: `hook` is a valid handle returned by `SetWinEventHook` on this thread.
    let _ = unsafe { UnhookWinEvent(hook) };
    WATCH.set(None);
}

unsafe extern "system" fn foreground(
    _hook: HWINEVENTHOOK,
    _event: u32,
    window: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    on_foreground(window);
}

/// `window` took the foreground: is it a game's? Never panics: it runs
/// under an `extern "system"` function.
fn on_foreground(window: HWND) {
    let process = Process::of(window);
    let path = process.as_ref().and_then(Process::path);
    WATCH.with(|watch| {
        let Ok(mut watch) = watch.try_borrow_mut() else {
            return;
        };
        let Some(watch) = watch.as_mut() else {
            return;
        };
        let (Some(process), Some(path)) = (process, path) else {
            if watch.excluded.swap(false, Ordering::Relaxed) {
                info!("excluded application left the foreground, resuming capture");
            }
            return;
        };
        let excluded = watch.catalog.is_excluded(&path);
        let was_excluded = watch.excluded.swap(excluded, Ordering::Relaxed);
        if excluded {
            if !was_excluded {
                info!(
                    "excluded application in the foreground, pausing capture: {}",
                    path.display()
                );
            }
            let ended = end_if_closed(&mut lock(&watch.playing));
            if ended {
                (watch.on_change)();
            }
            return;
        }
        if was_excluded {
            info!("excluded application left the foreground, resuming capture");
        }
        watch.apply_pending_catalog();
        let game = watch.catalog.find(&path);
        if game.is_none() && watch.scanned.elapsed() >= RESCAN_AFTER {
            watch.trigger_background_scan();
        }
        let changed = {
            let mut playing = lock(&watch.playing);
            let ended = end_if_closed(&mut playing);
            match game {
                None => {
                    debug!("in the foreground, not a known game: {}", path.display());
                    ended
                }
                Some(game) => {
                    let is_new = playing.as_ref().is_none_or(|playing| playing.game != game);
                    if is_new {
                        info!("game detected: {} ({})", game.name, path.display());
                    }
                    *playing = Some(Playing { game, process });
                    is_new
                }
            }
        };
        if changed {
            (watch.on_change)();
        }
    });
}

/// A process handle that can only query its path and whether it runs: the
/// least access there is, which anti-cheats grant (ADR-0006).
struct Process(Owned<HANDLE>);

// SAFETY: a process handle may be used and closed from any thread.
unsafe impl Send for Process {}

impl Process {
    fn of(window: HWND) -> Option<Self> {
        let mut id = 0;
        // SAFETY: `id` outlives the call; an invalid window gives 0.
        unsafe { GetWindowThreadProcessId(window, Some(&mut id)) };
        if id == 0 {
            return None;
        }
        let process = Self::open(id)?;
        // UWP / Microsoft Store games are hosted inside `ApplicationFrameHost.exe`;
        // the real game process owns the child `CoreWindow` inside that frame.
        if let Some(path) = process.path()
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case("ApplicationFrameHost.exe"))
            && let Some(child_pid) = find_uwp_child_pid(window, id)
            && let Some(child) = Self::open(child_pid)
        {
            return Some(child);
        }
        Some(process)
    }

    fn open(id: u32) -> Option<Self> {
        // SAFETY: the handle is owned, closed on drop.
        unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                false,
                id,
            )
        }
        .ok()
        // SAFETY: just opened, owned by nothing else.
        .map(|handle| Self(unsafe { Owned::new(handle) }))
    }

    fn path(&self) -> Option<PathBuf> {
        let mut stack = [0u16; 1024];
        let mut len = stack.len() as u32;
        // SAFETY: `stack` holds `len` UTF-16 code units.
        match unsafe {
            QueryFullProcessImageNameW(
                *self.0,
                PROCESS_NAME_WIN32,
                PWSTR(stack.as_mut_ptr()),
                &mut len,
            )
        } {
            Ok(()) => return Some(String::from_utf16_lossy(&stack[..len as usize]).into()),
            Err(e) if e.code() == ERROR_INSUFFICIENT_BUFFER.to_hresult() => {}
            Err(_) => return None,
        }
        let mut buffer = vec![0u16; 32_768];
        let mut len = buffer.len() as u32;
        // SAFETY: `buffer` holds `len` characters.
        unsafe {
            QueryFullProcessImageNameW(
                *self.0,
                PROCESS_NAME_WIN32,
                PWSTR(buffer.as_mut_ptr()),
                &mut len,
            )
        }
        .ok()?;
        Some(String::from_utf16_lossy(&buffer[..len as usize]).into())
    }

    fn running(&self) -> bool {
        // SAFETY: `self.0` is opened with `PROCESS_SYNCHRONIZE`; a 0 ms wait
        // returns `WAIT_TIMEOUT` if and only if the process has not exited,
        // avoiding `GetExitCodeProcess` false positives when exit code == 259.
        unsafe { WaitForSingleObject(*self.0, 0) == WAIT_TIMEOUT }
    }
}

/// Finds the first child window of a UWP `ApplicationFrameHost` window whose
/// owning PID differs from `host_pid`.
fn find_uwp_child_pid(frame: HWND, host_pid: u32) -> Option<u32> {
    struct Search {
        host_pid: u32,
        child_pid: Option<u32>,
    }

    unsafe extern "system" fn enum_child(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam` points to `Search` on the stack of `find_uwp_child_pid`.
        let search = unsafe { &mut *(lparam.0 as *mut Search) };
        let mut pid = 0u32;
        // SAFETY: `hwnd` is a valid window handle from `EnumChildWindows`.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid != 0 && pid != search.host_pid {
            search.child_pid = Some(pid);
            return BOOL(0);
        }
        BOOL(1)
    }

    let mut search = Search {
        host_pid,
        child_pid: None,
    };
    // SAFETY: `enum_child` does not unwind and `search` outlives `EnumChildWindows`.
    let _ = unsafe {
        EnumChildWindows(
            Some(frame),
            Some(enum_child),
            LPARAM(&raw mut search as isize),
        )
    };
    search.child_pid
}

/// A string value of the registry, if there is one.
fn text(root: HKEY, key: &str, value: &str) -> Option<String> {
    let (key, value) = (HSTRING::from(key), HSTRING::from(value));
    let mut size = 0u32;
    // SAFETY: a size query: no buffer.
    unsafe {
        RegGetValueW(
            root,
            &key,
            &value,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    }
    .ok()
    .ok()?;
    let mut buffer = vec![0u16; (size as usize).div_ceil(2)];
    // SAFETY: `buffer` holds `size` bytes; the string is NUL-terminated.
    unsafe {
        RegGetValueW(
            root,
            &key,
            &value,
            RRF_RT_REG_SZ,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&mut size),
        )
    }
    .ok()
    .ok()?;
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    Some(String::from_utf16_lossy(&buffer[..len]))
}

/// The names of the subkeys of `key`; none if it does not exist.
fn subkeys(root: HKEY, key: &str) -> Vec<String> {
    let mut opened = HKEY::default();
    // SAFETY: `opened` receives the key, closed below.
    let status = unsafe { RegOpenKeyExW(root, &HSTRING::from(key), None, KEY_READ, &mut opened) };
    if status.is_err() {
        return Vec::new();
    }
    let mut names = Vec::new();
    // A key name has at most 255 characters.
    let mut name = [0u16; 256];
    for index in 0.. {
        let mut len = name.len() as u32;
        // SAFETY: `name` holds `len` characters.
        let status = unsafe {
            RegEnumKeyExW(
                opened,
                index,
                Some(PWSTR(name.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
        };
        if status.is_err() {
            break;
        }
        names.push(String::from_utf16_lossy(&name[..len as usize]));
    }
    // SAFETY: opened above, not used after.
    let _ = unsafe { RegCloseKey(opened) };
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lists what this PC has: a look at the real libraries.
    #[test]
    #[ignore = "reads this PC's launchers"]
    fn lists_the_installed_games() {
        for game in installed_games() {
            println!("{game:?}");
        }
    }

    #[test]
    fn follows_a_process_until_it_ends() {
        let mut child = std::process::Command::new("ping")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let process = Process::open(child.id()).unwrap();
        let path = process.path().unwrap();
        assert!(
            path.file_name().unwrap().eq_ignore_ascii_case("ping.exe"),
            "{path:?}"
        );
        assert!(process.running());
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(!process.running());
    }
}

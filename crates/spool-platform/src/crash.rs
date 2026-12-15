//! Local crash reports and Windows minidumps (PRV-05):
//! writes panic reports (`.crash.txt`, with home folder redacted) and, on
//! Windows, unhandled-exception minidumps (`.dmp` via `MiniDumpWriteDump`) into
//! `%LOCALAPPDATA%\Spool\crashes`. Nothing is ever uploaded automatically
//! (PRV-02): the user inspects and attaches files manually to a bug report.

use std::backtrace::Backtrace;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use spool_core::paths::redact_home;

/// Maximum number of crash files kept in the local crashes directory.
const MAX_CRASH_FILES: usize = 10;

/// Installs a panic hook (writing a redacted `.crash.txt` report) and, on
/// Windows, an unhandled-exception filter (writing a `.dmp` minidump) into
/// `crashes_dir`.
pub fn install_crash_handlers(crashes_dir: PathBuf, app: &'static str, version: &'static str) {
    let _ = fs::create_dir_all(&crashes_dir);
    prune_old(&crashes_dir, MAX_CRASH_FILES);

    #[cfg(target_os = "windows")]
    win::install_minidump_handler(&crashes_dir, app);

    let home = spool_core::paths::home_dir()
        .map(|h| h.display().to_string())
        .unwrap_or_default();

    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current()
            .name()
            .unwrap_or("unnamed")
            .to_owned();
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "unknown".into());
        let message = panic_message(info);
        let backtrace = Backtrace::force_capture().to_string();
        let _ = write_panic_report(
            &crashes_dir,
            app,
            version,
            &thread,
            &location,
            &message,
            &backtrace,
            &home,
        );
        prev(info);
    }));
}

fn panic_message(info: &std::panic::PanicHookInfo<'_>) -> String {
    if let Some(s) = info.payload().downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = info.payload().downcast_ref::<String>() {
        s.clone()
    } else {
        "non-string panic payload".into()
    }
}

#[allow(clippy::too_many_arguments)]
fn write_panic_report(
    dir: &Path,
    app: &str,
    version: &str,
    thread: &str,
    location: &str,
    message: &str,
    backtrace: &str,
    home: &str,
) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let pid = std::process::id();
    let path = dir.join(format!("{app}-{secs}-{pid}.crash.txt"));
    let body = format!(
        "Spool crash report (local only — never sent automatically)\n\
         Application: {app} v{version}\n\
         Unix time:   {secs}\n\
         Thread:      {thread}\n\
         Location:    {location}\n\
         Message:     {message}\n\n\
         Backtrace:\n{backtrace}\n"
    );
    let redacted = redact_home(&body, home);
    fs::write(&path, redacted.as_bytes())?;
    prune_old(dir, MAX_CRASH_FILES);
    Ok(path)
}

/// Removes the oldest crash files in `dir` when more than `keep` exist.
fn prune_old(dir: &Path, keep: usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let path = e.path();
            let name = path.file_name()?.to_str()?;
            if !(name.ends_with(".dmp") || name.ends_with(".crash.txt")) {
                return None;
            }
            let modified = e.metadata().ok()?.modified().unwrap_or(UNIX_EPOCH);
            Some((modified, path))
        })
        .collect();
    if files.len() <= keep {
        return;
    }
    files.sort_by_key(|(time, _)| *time);
    let remove = files.len() - keep;
    for (_, path) in files.into_iter().take(remove) {
        let _ = fs::remove_file(path);
    }
}

#[cfg(target_os = "windows")]
mod win {
    use std::path::Path;
    use std::sync::OnceLock;
    use std::time::{SystemTime, UNIX_EPOCH};

    use windows::Win32::Foundation::{CloseHandle, GENERIC_WRITE};
    use windows::Win32::Storage::FileSystem::{
        CREATE_ALWAYS, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_NONE,
    };
    use windows::Win32::System::Diagnostics::Debug::{
        EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS, MINIDUMP_EXCEPTION_INFORMATION,
        MiniDumpNormal, MiniDumpWriteDump, SetUnhandledExceptionFilter,
    };
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId,
    };
    use windows::core::PCWSTR;

    struct DumpConfig {
        /// Pre-encoded UTF-16 prefix `"{dir}\\{app}-"` so the exception filter
        /// performs zero heap allocations when assembling the dump filename.
        prefix_utf16: Vec<u16>,
    }

    static DUMP_CONFIG: OnceLock<DumpConfig> = OnceLock::new();

    pub fn install_minidump_handler(dir: &Path, app: &'static str) {
        let prefix = format!("{}\\{app}-", dir.display());
        let _ = DUMP_CONFIG.set(DumpConfig {
            prefix_utf16: prefix.encode_utf16().collect(),
        });
        // SAFETY: `unhandled_exception` has the required `extern "system"` ABI
        // and only touches `OnceLock`, stack memory, and Win32 file/minidump APIs.
        unsafe {
            SetUnhandledExceptionFilter(Some(unhandled_exception));
        }
    }

    fn push_u16(buf: &mut [u16], len: &mut usize, val: u16) -> bool {
        if *len >= buf.len() {
            return false;
        }
        buf[*len] = val;
        *len += 1;
        true
    }

    fn push_u64_decimal(buf: &mut [u16], len: &mut usize, mut n: u64) -> bool {
        let mut digits = [0u16; 20];
        let mut count = 0usize;
        loop {
            digits[count] = b'0' as u16 + (n % 10) as u16;
            count += 1;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        while count > 0 {
            count -= 1;
            if !push_u16(buf, len, digits[count]) {
                return false;
            }
        }
        true
    }

    unsafe extern "system" fn unhandled_exception(pointers: *const EXCEPTION_POINTERS) -> i32 {
        if let Some(cfg) = DUMP_CONFIG.get() {
            let secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            // SAFETY: plain process/thread ID getters.
            let (pid, tid) = unsafe { (GetCurrentProcessId(), GetCurrentThreadId()) };
            let mut wide = [0u16; 1024];
            let mut ok = cfg.prefix_utf16.len() < wide.len();
            if ok {
                let mut len = cfg.prefix_utf16.len();
                wide[..len].copy_from_slice(&cfg.prefix_utf16);
                ok = push_u64_decimal(&mut wide, &mut len, secs)
                    && push_u16(&mut wide, &mut len, b'-' as u16)
                    && push_u64_decimal(&mut wide, &mut len, u64::from(pid))
                    && push_u16(&mut wide, &mut len, b'.' as u16)
                    && push_u16(&mut wide, &mut len, b'd' as u16)
                    && push_u16(&mut wide, &mut len, b'm' as u16)
                    && push_u16(&mut wide, &mut len, b'p' as u16)
                    && push_u16(&mut wide, &mut len, 0);
            }
            if ok {
                // SAFETY: `wide` is NUL-terminated when `ok` is true; handle is closed below.
                let opened = unsafe {
                    CreateFileW(
                        PCWSTR(wide.as_ptr()),
                        GENERIC_WRITE.0,
                        FILE_SHARE_NONE,
                        None,
                        CREATE_ALWAYS,
                        FILE_ATTRIBUTE_NORMAL,
                        None,
                    )
                };
                if let Ok(file) = opened {
                    let info = MINIDUMP_EXCEPTION_INFORMATION {
                        ThreadId: tid,
                        ExceptionPointers: pointers.cast_mut(),
                        ClientPointers: false.into(),
                    };
                    // SAFETY: `file` is an open writable handle; `info` points to
                    // `pointers` for the duration of this call.
                    let _ = unsafe {
                        MiniDumpWriteDump(
                            GetCurrentProcess(),
                            pid,
                            file,
                            MiniDumpNormal,
                            Some(&raw const info),
                            None,
                            None,
                        )
                    };
                    // SAFETY: `file` was just opened by `CreateFileW`.
                    let _ = unsafe { CloseHandle(file) };
                }
            }
        }
        EXCEPTION_CONTINUE_SEARCH
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("spool-crash-{label}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn writes_redacted_panic_report_and_prunes_old_files() {
        let dir = temp_dir("panic");
        let path = write_panic_report(
            &dir,
            "spoold",
            "0.2.0",
            "worker",
            r"C:\Users\alice\Spool\src\main.rs:42:5",
            "boom",
            r"0: C:\Users\alice\Spool\src\main.rs",
            r"C:\Users\alice",
        )
        .unwrap();

        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("spoold v0.2.0"));
        assert!(text.contains("boom"));
        assert!(
            !text.contains("alice"),
            "home directory was not redacted: {text}"
        );

        // Create 12 dummy crash files and verify pruning keeps MAX_CRASH_FILES.
        for i in 0..12 {
            fs::write(dir.join(format!("old-{i:02}.dmp")), b"dmp").unwrap();
        }
        prune_old(&dir, MAX_CRASH_FILES);
        let remaining = fs::read_dir(&dir).unwrap().count();
        assert_eq!(remaining, MAX_CRASH_FILES);

        let _ = fs::remove_dir_all(&dir);
    }
}

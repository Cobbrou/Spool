//! What the logs need to know about this machine, and opening a folder for
//! the user (`spool logs`), opening a web page in the default browser.

use std::io;
use std::path::Path;

use windows::Win32::System::Registry::{
    HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, w};

const VERSION: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
const CPU: &str = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";

/// One line: `Windows 11 26H2 (build 26300.7171), 12th Gen Intel(R)
/// Core(TM) i5-12500H (16 threads), 16 GB of RAM`; what cannot be read is
/// left out.
pub fn system() -> String {
    let build = text(VERSION, "CurrentBuild").unwrap_or_default();
    // ProductName still says "Windows 10" on Windows 11: the build tells.
    let name = match build.parse::<u32>() {
        Ok(n) if n >= 22_000 => "Windows 11",
        Ok(_) => "Windows 10",
        Err(_) => "Windows",
    };
    let mut line = name.to_owned();
    if let Some(version) = text(VERSION, "DisplayVersion") {
        line += &format!(" {version}");
    }
    if !build.is_empty() {
        line += &format!(" (build {build}");
        if let Some(ubr) = dword(VERSION, "UBR") {
            line += &format!(".{ubr}");
        }
        line += ")";
    }
    if let Some(cpu) = text(CPU, "ProcessorNameString") {
        line += &format!(", {}", cpu.trim());
    }
    if let Ok(threads) = std::thread::available_parallelism() {
        line += &format!(" ({threads} threads)");
    }
    let mut memory = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: valid out-pointer with its dwLength set.
    if unsafe { GlobalMemoryStatusEx(&mut memory) }.is_ok() {
        let gb = (memory.ullTotalPhys as f64 / (1u64 << 30) as f64).round();
        line += &format!(", {gb} GB of RAM");
    }
    line
}

/// Opens `dir` in the file explorer, without waiting for it.
pub fn open_folder(dir: &Path) -> io::Result<()> {
    std::process::Command::new("explorer.exe")
        .arg(dir)
        .spawn()
        .map(drop)
}

/// Opens the web page `url` in the default browser, without waiting for it.
/// `explorer.exe <url>` would not do: it opens a folder instead of a long URL
/// such as an OAuth sign-in page. Anything but `http(s)://` is refused, as
/// the shell would run a file or a program.
pub fn open_url(url: &str) -> io::Result<()> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("not a web address: {url}"),
        ));
    }
    // SAFETY: every string is NUL-terminated and outlives the call; no
    // window owns it.
    let result = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            &HSTRING::from(url),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    // Above 32 is success; the rest are error codes.
    if result.0 as isize > 32 {
        Ok(())
    } else {
        Err(io::Error::other(format!(
            "Windows cannot open {url} (error {})",
            result.0 as isize
        )))
    }
}

fn text(key: &str, value: &str) -> Option<String> {
    let mut buffer = [0u16; 256];
    let mut size = size_of_val(&buffer) as u32;
    // SAFETY: `buffer` holds `size` bytes; strings are NUL-terminated.
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(key),
            &HSTRING::from(value),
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

fn dword(key: &str, value: &str) -> Option<u32> {
    let mut data = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: `data` holds `size` bytes; strings are NUL-terminated.
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &HSTRING::from(key),
            &HSTRING::from(value),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut data).cast()),
            Some(&mut size),
        )
    }
    .ok()
    .ok()?;
    Some(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_the_system() {
        let line = system();
        assert!(line.starts_with("Windows"), "{line}");
        assert!(line.contains("(build "), "{line}");
        assert!(line.contains(" threads)"), "{line}");
        assert!(line.ends_with(" GB of RAM"), "{line}");
    }

    #[test]
    fn opens_web_addresses_only() {
        for url in [
            r"C:\Windows\System32\calc.exe",
            "file:///C:/",
            "ms-settings:",
        ] {
            let error = open_url(url).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{url}");
        }
    }
}

//! Start with Windows (UX-07): the user's `Run` registry key, which needs no
//! administrator rights and shows up in the Task Manager's startup apps.

use std::path::Path;

use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW,
};
use windows::core::{HSTRING, Result, w};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// Starts `exe` at the user's login when `on`, else stops starting it.
pub fn set_autostart(exe: &Path, on: bool) -> Result<()> {
    set(RUN, exe, on)
}

fn set(key: &str, exe: &Path, on: bool) -> Result<()> {
    let key = HSTRING::from(key);
    if !on {
        // SAFETY: valid NUL-terminated strings.
        let status = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &key, w!("Spool")) };
        return if status == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            status.ok()
        };
    }
    // Quoted: the path may hold spaces.
    let command: Vec<u16> = format!("\"{}\"\0", exe.display()).encode_utf16().collect();
    // SAFETY: valid NUL-terminated strings; `command` outlives the call and
    // its byte length is given.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &key,
            w!("Spool"),
            REG_SZ.0,
            Some(command.as_ptr().cast()),
            u32::try_from(command.len() * 2).unwrap_or(0),
        )
    }
    .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::{RRF_RT_REG_SZ, RegDeleteTreeW, RegGetValueW};

    fn read(key: &str) -> Option<String> {
        let mut buffer = [0u16; 512];
        let mut size = u32::try_from(size_of_val(&buffer)).unwrap();
        // SAFETY: `buffer` holds `size` bytes.
        unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(key),
                w!("Spool"),
                RRF_RT_REG_SZ,
                None,
                Some(buffer.as_mut_ptr().cast()),
                Some(&mut size),
            )
        }
        .ok()
        .ok()?;
        let len = buffer.iter().position(|&c| c == 0).unwrap();
        Some(String::from_utf16(&buffer[..len]).unwrap())
    }

    #[test]
    fn writes_then_removes_the_quoted_command() {
        // A key of its own: a test must not make anything start at login.
        let key = format!(r"Software\Spool\Test\autostart-{}", std::process::id());
        let exe = Path::new(r"C:\Program Files\Spool\spoold.exe");
        set(&key, exe, true).unwrap();
        assert_eq!(
            read(&key).as_deref(),
            Some(r#""C:\Program Files\Spool\spoold.exe""#)
        );
        set(&key, exe, false).unwrap();
        assert_eq!(read(&key), None);
        // Removing twice is fine.
        set(&key, exe, false).unwrap();
        // SAFETY: valid NUL-terminated string.
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key)) }
            .ok()
            .unwrap();
    }
}

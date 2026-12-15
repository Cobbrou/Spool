//! Copies a clip to the clipboard as a file (SHR-01), as the file explorer
//! does: pasted into Discord, a chat or a folder, the file itself arrives.

use std::io;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
};
use windows::core::w;

/// `CF_HDROP` (winuser.h): a list of files.
const CF_HDROP: u32 = 15;

/// `DROPFILES` (shlobj_core.h), the header of a `CF_HDROP` list; declared
/// here rather than pulling in the whole `Win32_UI_Shell` binding.
#[repr(C)]
struct DropFiles {
    /// Where the file names start, from the header's start.
    files: u32,
    point: [i32; 2],
    non_client: i32,
    wide: i32,
}

/// Puts the file at `path` on the clipboard, replacing what was there. It
/// stays there after this process exits.
pub fn copy_file(path: &Path) -> io::Result<()> {
    let path = std::path::absolute(path)?;
    // The names, NUL-terminated, then an empty name that ends the list.
    let names: Vec<u16> = path.as_os_str().encode_wide().chain([0, 0]).collect();
    let header = size_of::<DropFiles>();
    let size = header + names.len() * size_of::<u16>();

    // The clipboard needs an owner window for SetClipboardData to succeed:
    // a message-only one, for the time of the copy. The data outlives it.
    // SAFETY: the "STATIC" class is built into user32; no parent but the
    // message-only one, no menu, no creation data.
    let owner = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            None,
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )
    }?;
    let copied = put(owner, size, |memory| {
        // SAFETY: `memory` holds `size` bytes, from GlobalAlloc (aligned for
        // any type): the header, then `names`.
        unsafe {
            memory.cast::<DropFiles>().write(DropFiles {
                files: header as u32,
                point: [0, 0],
                non_client: 0,
                wide: 1,
            });
            std::ptr::copy_nonoverlapping(
                names.as_ptr(),
                memory.add(header).cast::<u16>(),
                names.len(),
            );
        }
    });
    // SAFETY: `owner` was created above by this thread.
    let _ = unsafe { DestroyWindow(owner) };
    copied
}

/// Allocates `size` bytes of global memory, has `fill` write them, then
/// hands them to the clipboard as `CF_HDROP`.
fn put(owner: HWND, size: usize, fill: impl FnOnce(*mut u8)) -> io::Result<()> {
    // SAFETY: plain allocation; freed below unless the clipboard takes it.
    let memory = unsafe { GlobalAlloc(GMEM_MOVEABLE, size) }?;
    // SAFETY: `memory` is a movable block of `size` bytes, locked for the
    // time of `fill`.
    let locked = unsafe { GlobalLock(memory) };
    if locked.is_null() {
        // SAFETY: allocated above, never handed out.
        let _ = unsafe { GlobalFree(Some(memory)) };
        return Err(io::Error::last_os_error());
    }
    fill(locked.cast());
    // SAFETY: locked once above. Fails with NO_ERROR once unlocked, as
    // expected: the result says nothing.
    let _ = unsafe { GlobalUnlock(memory) };

    // SAFETY: `owner` is a live window of this thread; the clipboard is
    // closed again on every path once opened.
    let result = unsafe {
        // Another program (a clipboard manager, Discord) may hold the
        // clipboard for a moment: retry for up to 100 ms (SHR-09).
        let mut opened = OpenClipboard(Some(owner));
        for _ in 0..5 {
            if opened.is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            opened = OpenClipboard(Some(owner));
        }
        opened.and_then(|()| {
            let set = EmptyClipboard()
                .and_then(|()| SetClipboardData(CF_HDROP, Some(HANDLE(memory.0))).map(drop));
            let _ = CloseClipboard();
            set
        })
    };
    if result.is_err() {
        // SAFETY: the clipboard did not take it: still ours to free.
        let _ = unsafe { GlobalFree(Some(memory)) };
    }
    result.map_err(|e| {
        io::Error::other(format!(
            "cannot copy to the clipboard: {} (another program may be using it: try again)",
            e.message()
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads the clipboard's file list back through DragQueryFile's format.
    #[test]
    #[ignore = "replaces the clipboard of the desktop session"]
    fn copies_a_file_to_the_clipboard() {
        use windows::Win32::System::DataExchange::GetClipboardData;

        let path = std::env::temp_dir().join("spool clipboard é.mp4");
        std::fs::write(&path, b"clip").unwrap();
        // Another program, or a parallel test run, may hold the clipboard.
        let mut copied = copy_file(&path);
        for _ in 0..20 {
            if copied.is_ok() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
            copied = copy_file(&path);
        }
        copied.unwrap();
        // SAFETY: test-only reading of the CF_HDROP block put above.
        let names = unsafe {
            OpenClipboard(None).unwrap();
            let data = GetClipboardData(CF_HDROP).unwrap();
            let memory = windows::Win32::Foundation::HGLOBAL(data.0);
            let header = GlobalLock(memory).cast::<DropFiles>();
            assert_eq!((*header).wide, 1);
            let names = header
                .cast::<u8>()
                .add((*header).files as usize)
                .cast::<u16>();
            let len = (0..).find(|&i| *names.add(i) == 0).unwrap();
            let name = String::from_utf16(std::slice::from_raw_parts(names, len)).unwrap();
            assert_eq!(*names.add(len + 1), 0, "the list ends");
            let _ = GlobalUnlock(memory);
            CloseClipboard().unwrap();
            name
        };
        assert_eq!(names, path.to_str().unwrap());
        std::fs::remove_file(&path).unwrap();
    }
}

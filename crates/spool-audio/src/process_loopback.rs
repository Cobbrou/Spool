//! Per-application WASAPI Process Loopback (AUD-04, Windows 10 20348+ / Windows 11).
//!
//! Uses `ActivateAudioInterfaceAsync` with `VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK`
//! and `AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK` to capture only a target
//! process tree (`Include`) or everything except a target process tree
//! (`Exclude`), with zero injection and zero memory reading (ADR-0006).

use std::mem::{ManuallyDrop, size_of};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, E_FAIL};
use windows::Win32::Media::Audio::{
    AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
    AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS,
    ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
    IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl,
    IAudioClient, PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
    PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE, VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{BLOB, IAgileObject, IAgileObject_Impl};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Variant::VT_BLOB;
use windows::core::{HRESULT, Interface, Ref, implement};

use crate::wasapi::AudioError;

/// Maximum time to wait for `ActivateAudioInterfaceAsync` to complete.
const ACTIVATE_TIMEOUT: Duration = Duration::from_secs(5);

/// Whether process loopback includes or excludes the target process tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessLoopbackMode {
    /// Capture only audio rendered by the target process and its children.
    Include,
    /// Capture all desktop audio except the target process and its children.
    Exclude,
}

/// Target application for per-application WASAPI Process Loopback (AUD-04).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessLoopback {
    /// Executable file name (e.g. `"Discord.exe"`, `"eldenring.exe"`), matched
    /// case-insensitively against running processes.
    pub exe: String,
    pub mode: ProcessLoopbackMode,
}

/// Finds a running process ID whose executable file name matches `exe`
/// (case-insensitive, comparing only the file name component).
///
/// When multiple processes share the same name (e.g. Chromium / Electron apps
/// such as Discord), returns the root-most process whose parent does not share
/// the same executable name so `PROCESS_LOOPBACK_MODE_*_TARGET_PROCESS_TREE`
/// covers the entire process tree.
pub fn find_process_id_by_name(exe: &str) -> Option<u32> {
    let target = exe_basename(exe);
    if target.is_empty() {
        return None;
    }
    let entries = snapshot_processes()?;
    pick_root_pid(&entries, target)
}

fn exe_basename(exe: &str) -> &str {
    exe.trim().rsplit(['\\', '/']).next().unwrap_or("").trim()
}

fn pick_root_pid(entries: &[(u32, u32, String)], target: &str) -> Option<u32> {
    let matching: Vec<(u32, u32)> = entries
        .iter()
        .filter(|(_, _, name)| name.eq_ignore_ascii_case(target))
        .map(|&(pid, ppid, _)| (pid, ppid))
        .collect();
    if matching.is_empty() {
        return None;
    }
    // Prefer a matching process whose parent is NOT also in `matching` (the
    // tree root for multi-process apps like Discord or Chrome).
    matching
        .iter()
        .find(|&&(_, ppid)| !matching.iter().any(|&(pid, _)| pid == ppid))
        .or_else(|| matching.first())
        .map(|&(pid, _)| pid)
}

fn snapshot_processes() -> Option<Vec<(u32, u32, String)>> {
    // SAFETY: `CreateToolhelp32Snapshot` returns a valid handle or Err; closed
    // before returning. `dwSize` is initialized before `Process32FirstW`.
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut out = Vec::new();
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                out.push((entry.th32ProcessID, entry.th32ParentProcessID, name));
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
        Some(out)
    }
}

#[implement(IActivateAudioInterfaceCompletionHandler, IAgileObject)]
struct ActivationHandler {
    done: Mutex<bool>,
    ready: Condvar,
}

impl ActivationHandler {
    fn new() -> Self {
        Self {
            done: Mutex::new(false),
            ready: Condvar::new(),
        }
    }

    fn wait(&self, timeout: Duration) -> bool {
        let guard = self.done.lock().unwrap_or_else(|e| e.into_inner());
        let (guard, _) = self
            .ready
            .wait_timeout_while(guard, timeout, |done| !*done)
            .unwrap_or_else(|e| e.into_inner());
        *guard
    }
}

impl IAgileObject_Impl for ActivationHandler_Impl {}

impl IActivateAudioInterfaceCompletionHandler_Impl for ActivationHandler_Impl {
    fn ActivateCompleted(
        &self,
        _operation: Ref<'_, IActivateAudioInterfaceAsyncOperation>,
    ) -> windows::core::Result<()> {
        let mut guard = self.done.lock().unwrap_or_else(|e| e.into_inner());
        *guard = true;
        self.ready.notify_all();
        Ok(())
    }
}

/// Activates an `IAudioClient` configured for WASAPI Process Loopback on `pid`.
pub(crate) fn activate_process_loopback(
    pid: u32,
    mode: ProcessLoopbackMode,
) -> Result<IAudioClient, AudioError> {
    let loopback_mode = match mode {
        ProcessLoopbackMode::Include => PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
        ProcessLoopbackMode::Exclude => PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE,
    };
    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: loopback_mode,
            },
        },
    };
    // Wrap in ManuallyDrop so `PROPVARIANT::drop` never calls `CoTaskMemFree`
    // on our stack-allocated `params` blob.
    let mut prop = ManuallyDrop::new(PROPVARIANT::default());
    // SAFETY: writing a `VT_BLOB` pointing to `params` which outlives the
    // `ActivateAudioInterfaceAsync` call and its completion wait.
    unsafe {
        let inner = &mut prop.Anonymous.Anonymous;
        inner.vt = VT_BLOB;
        inner.Anonymous.blob = BLOB {
            cbSize: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
            pBlobData: (&mut params as *mut AUDIOCLIENT_ACTIVATION_PARAMS).cast::<u8>(),
        };
    }

    let handler = ActivationHandler::new();
    let handler_com: IActivateAudioInterfaceCompletionHandler = handler.into();
    // SAFETY: `VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK`, `IAudioClient::IID`,
    // `prop`, and `handler_com` are all valid for the duration of the call;
    // `op` is kept alive until `ActivateCompleted` signals.
    let op = unsafe {
        ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&*prop as *const PROPVARIANT),
            &handler_com,
        )?
    };
    // SAFETY: `handler_com` was just created from `ActivationHandler` above.
    let impl_ref: &ActivationHandler = unsafe { windows::core::AsImpl::as_impl(&handler_com) };
    if !impl_ref.wait(ACTIVATE_TIMEOUT) {
        return Err(AudioError::Windows(windows::core::Error::from(E_FAIL)));
    }
    let mut hr = HRESULT(0);
    let mut activated = None;
    // SAFETY: `ActivateCompleted` has already signaled, so `GetActivateResult`
    // returns the final activation status and interface pointer.
    unsafe {
        op.GetActivateResult(&mut hr, &mut activated)?;
    }
    hr.ok()?;
    let unknown = activated.ok_or_else(|| windows::core::Error::from(E_FAIL))?;
    Ok(unknown.cast::<IAudioClient>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_root_process_of_multi_process_app() {
        let entries = vec![
            (100, 1, "explorer.exe".into()),
            (200, 100, "Discord.exe".into()),
            (201, 200, "Discord.exe".into()),
            (202, 201, "discord.exe".into()),
        ];
        assert_eq!(pick_root_pid(&entries, "discord.exe"), Some(200));
        assert_eq!(pick_root_pid(&entries, "Missing.exe"), None);
    }

    #[test]
    fn extracts_exe_basename() {
        assert_eq!(
            exe_basename(r"C:\Games\EldenRing\eldenring.exe"),
            "eldenring.exe"
        );
        assert_eq!(exe_basename("  Discord.exe  "), "Discord.exe");
        assert_eq!(exe_basename(""), "");
    }
}

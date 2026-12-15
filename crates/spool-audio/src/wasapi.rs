//! WASAPI backend: system audio (AUD-01, loopback of the default render
//! device) and microphone (AUD-02, the default capture device), from phase 0
//! spike 4 (`tools/spike-wgc`).
//!
//! Shared mode, event-driven, 48 kHz float stereo: WASAPI converts the
//! device's format (`AUTOCONVERTPCM`), so there is no resampler of our own.
//! Every WASAPI packet carries the QPC time of its first sample, which places
//! it on the [`Timeline`] shared with the video: what [`WasapiSource::read`]
//! hands out follows on without gap from the origin.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use thiserror::Error;
use tracing::{debug, info, warn};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY, AUDCLNT_BUFFERFLAGS_SILENT,
    AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR, AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
    AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, DEVICE_STATE_ACTIVE,
    IAudioCaptureClient, IAudioClient, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
    WAVEFORMATEX, eCapture, eConsole, eRender,
};
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, STGM_READ,
};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::Threading::{
    AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW,
    WaitForSingleObject,
};
use windows::core::{HSTRING, w};

use crate::timeline::Timeline;
use crate::{CHANNELS, SAMPLE_RATE};

/// WASAPI's buffer: room for a late wake-up (100 ns units, 200 ms).
const BUFFER_100NS: i64 = 2_000_000;
/// A source silent this long is idle: an idle loopback sends no packet.
const IDLE: Duration = Duration::from_millis(100);
/// Silence for an idle source stops this far behind now, leaving room for
/// packets still in flight (100 ns units, 50 ms).
const IN_FLIGHT_100NS: i64 = 500_000;

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("no {0} device found: check the sound settings of Windows")]
    NoDevice(&'static str),
    #[error("the {0} device was disconnected or reconfigured")]
    Invalidated(&'static str),
    #[error("audio capture failed: {0}")]
    Windows(#[from] windows::core::Error),
}

/// What to capture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Endpoint {
    /// Loopback of the default output device (or process-filtered loopback):
    /// what the user hears.
    System,
    /// The default input device.
    Microphone,
    /// Dedicated per-application loopback track (e.g. voice chat, AUD-03/AUD-04).
    Voice,
}

impl Endpoint {
    pub fn name(self) -> &'static str {
        match self {
            Self::System => "system audio",
            Self::Microphone => "microphone",
            Self::Voice => "voice chat",
        }
    }

    fn check<T>(self, result: windows::core::Result<T>) -> Result<T, AudioError> {
        result.map_err(|e| {
            if e.code() == AUDCLNT_E_DEVICE_INVALIDATED {
                AudioError::Invalidated(self.name())
            } else {
                e.into()
            }
        })
    }
}

/// The next samples of the timeline.
#[derive(Debug)]
pub enum Samples<'a> {
    /// One `[left, right]` per sample.
    Data(&'a [[f32; CHANNELS]]),
    Silence(usize),
}

/// An active WASAPI audio endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioDevice {
    /// Stable Windows endpoint ID (passed to `IMMDeviceEnumerator::GetDevice`).
    pub id: String,
    /// Human-readable device name from Windows sound settings.
    pub name: String,
    /// True when this is currently Windows' default console endpoint.
    pub is_default: bool,
}

fn device_id_string(device: &IMMDevice) -> windows::core::Result<String> {
    // SAFETY: `GetId` returns a COM-allocated UTF-16 string that must be freed
    // with `CoTaskMemFree`.
    unsafe {
        let raw = device.GetId()?;
        let id = raw.to_string().unwrap_or_default();
        CoTaskMemFree(Some(raw.0.cast()));
        Ok(id)
    }
}

fn device_friendly_name(device: &IMMDevice) -> String {
    // SAFETY: plain COM property-store read on a valid `IMMDevice`.
    unsafe {
        device
            .OpenPropertyStore(STGM_READ)
            .and_then(|store| store.GetValue(&PKEY_Device_FriendlyName))
            .map(|value| value.to_string())
            .unwrap_or_default()
    }
}

/// Lists all active Windows audio endpoints for `endpoint` (render devices for
/// [`Endpoint::System`], capture devices for [`Endpoint::Microphone`]).
pub fn list_devices(endpoint: Endpoint) -> Result<Vec<AudioDevice>, AudioError> {
    // SAFETY: COM initialization of this thread, harmless if already done.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let flow = match endpoint {
        Endpoint::System | Endpoint::Voice => eRender,
        Endpoint::Microphone => eCapture,
    };
    // SAFETY: plain COM calls on valid objects; `count` bounds `Item(i)`.
    let mut out = unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let default_id = enumerator
            .GetDefaultAudioEndpoint(flow, eConsole)
            .ok()
            .and_then(|dev| device_id_string(&dev).ok());
        let collection = enumerator.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
        let count = collection.GetCount()?;
        let mut devices = Vec::with_capacity(count as usize);
        for i in 0..count {
            let Ok(device) = collection.Item(i) else {
                continue;
            };
            let Ok(id) = device_id_string(&device) else {
                continue;
            };
            if id.is_empty() {
                continue;
            }
            let name = device_friendly_name(&device);
            let is_default = default_id.as_deref() == Some(id.as_str());
            devices.push(AudioDevice {
                id,
                name: if name.is_empty() {
                    endpoint.name().to_owned()
                } else {
                    name
                },
                is_default,
            });
        }
        devices
    };
    out.sort_by(|a, b| {
        b.is_default
            .cmp(&a.is_default)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(out)
}

/// A running WASAPI capture stream.
pub struct WasapiSource {
    endpoint: Endpoint,
    name: String,
    client: IAudioClient,
    capture: IAudioCaptureClient,
    event: HANDLE,
    mmcss: Option<HANDLE>,
    timeline: Timeline,
    last_packet: Instant,
    /// Gaps since the last [`Self::take_discontinuities`] (BUF-11).
    discontinuities: u64,
}

impl WasapiSource {
    /// Opens the default device of `endpoint` and starts capturing, on a
    /// timeline whose sample 0 is `origin_100ns` (see [`qpc_100ns`]).
    ///
    /// Registers the calling thread with MMCSS ("Pro Audio") until the source
    /// is dropped: open, read and drop it on the thread dedicated to it.
    pub fn open(endpoint: Endpoint, origin_100ns: i64) -> Result<Self, AudioError> {
        Self::open_device(endpoint, None, origin_100ns)
    }

    /// Opens a specific WASAPI device by `device_id` (or the default device
    /// when `None`), falling back to the default device if the chosen endpoint
    /// is no longer present.
    pub fn open_device(
        endpoint: Endpoint,
        device_id: Option<&str>,
        origin_100ns: i64,
    ) -> Result<Self, AudioError> {
        // SAFETY: COM initialization of this thread, harmless if already done
        // (S_FALSE or RPC_E_CHANGED_MODE). Never undone: the thread is ours.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let (flow, loopback) = match endpoint {
            Endpoint::System | Endpoint::Voice => (eRender, AUDCLNT_STREAMFLAGS_LOOPBACK),
            Endpoint::Microphone => (eCapture, 0),
        };
        // SAFETY: plain COM calls on valid objects.
        let (name, client) = unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let selected = device_id
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .and_then(|id| {
                    let wide = HSTRING::from(id);
                    match devices.GetDevice(&wide) {
                        Ok(dev) => Some(dev),
                        Err(e) => {
                            warn!(
                                "{}: configured device not available ({e}), falling back to default",
                                endpoint.name()
                            );
                            None
                        }
                    }
                });
            let device = match selected {
                Some(dev) => dev,
                None => devices
                    .GetDefaultAudioEndpoint(flow, eConsole)
                    .map_err(|_| AudioError::NoDevice(endpoint.name()))?,
            };
            let name = device_friendly_name(&device);
            // A muted microphone records silence: worth a line in the logs.
            if let Ok(volume) = device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                let level = volume.GetMasterVolumeLevelScalar().unwrap_or(-1.0);
                info!("{}: {name}, volume {:.0} %", endpoint.name(), level * 100.0);
                if volume.GetMute().is_ok_and(|muted| muted.as_bool()) {
                    warn!("{}: {name} is muted", endpoint.name());
                }
            }
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            (name, client)
        };
        Self::start_client(endpoint, name, client, loopback, origin_100ns)
    }

    /// Opens a per-application WASAPI Process Loopback stream (AUD-04,
    /// Windows 10 20348+ / Windows 11) for the given process ID and mode.
    pub fn open_process_loopback(
        endpoint: Endpoint,
        pid: u32,
        mode: crate::process_loopback::ProcessLoopbackMode,
        label: String,
        origin_100ns: i64,
    ) -> Result<Self, AudioError> {
        // SAFETY: COM initialization of this thread, harmless if already done.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let client = crate::process_loopback::activate_process_loopback(pid, mode)?;
        Self::start_client(
            endpoint,
            label,
            client,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            origin_100ns,
        )
    }

    fn start_client(
        endpoint: Endpoint,
        name: String,
        client: IAudioClient,
        loopback: u32,
        origin_100ns: i64,
    ) -> Result<Self, AudioError> {
        let block = (CHANNELS * size_of::<f32>()) as u16;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
            nChannels: CHANNELS as u16,
            nSamplesPerSec: SAMPLE_RATE,
            nAvgBytesPerSec: SAMPLE_RATE * u32::from(block),
            nBlockAlign: block,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        // SAFETY: `client` is a valid COM object and `format` outlives
        // `Initialize`, which copies it.
        let capture: IAudioCaptureClient = unsafe {
            endpoint.check(client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                    | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                    | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY
                    | loopback,
                BUFFER_100NS,
                0,
                &format,
                None,
            ))?;
            client.GetService()?
        };
        // SAFETY: an auto-reset event with no name or security attributes.
        let event = unsafe { CreateEventW(None, false, false, None)? };
        let mut source = Self {
            endpoint,
            name,
            client,
            capture,
            event,
            mmcss: None,
            timeline: Timeline::new(origin_100ns),
            last_packet: Instant::now(),
            discontinuities: 0,
        };
        // SAFETY: valid client and event; the event outlives the stream
        // (closed in Drop, after Stop).
        unsafe {
            endpoint.check(source.client.SetEventHandle(source.event))?;
            endpoint.check(source.client.Start())?;
        }
        let mut task = 0;
        // SAFETY: registers this thread; reverted in Drop.
        match unsafe { AvSetMmThreadCharacteristicsW(w!("Pro Audio"), &mut task) } {
            Ok(handle) => source.mmcss = Some(handle),
            Err(e) => warn!("{}: MMCSS registration failed: {e}", endpoint.name()),
        }
        Ok(source)
    }

    /// Friendly name of the device.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Waits up to `timeout` for audio and hands what is ready to `out`, in
    /// order, continuing the timeline without gap.
    pub fn read(
        &mut self,
        timeout: Duration,
        out: &mut dyn FnMut(Samples<'_>),
    ) -> Result<(), AudioError> {
        let ms = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
        // SAFETY: valid event handle.
        if unsafe { WaitForSingleObject(self.event, ms) } == WAIT_OBJECT_0
            && self.read_packets(out)?
        {
            self.last_packet = Instant::now();
        } else if self.last_packet.elapsed() > IDLE {
            let silence = self.timeline.silence_until(qpc_100ns() - IN_FLIGHT_100NS);
            if silence > 0 {
                out(Samples::Silence(silence));
            }
        }
        Ok(())
    }

    /// Gaps in the captured audio since the last call: discontinuities
    /// WASAPI reports and silence inserted to fill a hole (BUF-11).
    pub fn take_discontinuities(&mut self) -> u64 {
        std::mem::take(&mut self.discontinuities)
    }

    /// Hands out every pending WASAPI packet. False if there was none.
    fn read_packets(&mut self, out: &mut dyn FnMut(Samples<'_>)) -> Result<bool, AudioError> {
        let endpoint = self.endpoint;
        let mut got = false;
        loop {
            // SAFETY: valid capture client.
            if endpoint.check(unsafe { self.capture.GetNextPacketSize() })? == 0 {
                return Ok(got);
            }
            let (mut data, mut count, mut flags, mut qpc) = (std::ptr::null_mut(), 0, 0, 0);
            // SAFETY: valid out-pointers; the buffer stays valid until ReleaseBuffer.
            endpoint.check(unsafe {
                self.capture
                    .GetBuffer(&mut data, &mut count, &mut flags, None, Some(&mut qpc))
            })?;
            got = true;
            if flags & AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY.0 as u32 != 0 {
                debug!("{}: discontinuity", endpoint.name());
                self.discontinuities += 1;
            }
            let frames = count as usize;
            let placement = if flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 != 0 {
                debug!("{}: timestamp error, placing contiguously", endpoint.name());
                self.timeline.advance_contiguous(frames);
                crate::timeline::Placement {
                    silence: 0,
                    skip: 0,
                }
            } else {
                self.timeline.place(qpc as i64, frames)
            };
            if placement.silence > 0 {
                self.discontinuities += 1;
                debug!(
                    "{}: {} samples of silence inserted",
                    endpoint.name(),
                    placement.silence
                );
                out(Samples::Silence(placement.silence));
            }
            if placement.skip > 0 {
                debug!(
                    "{}: {} overlapping samples dropped",
                    endpoint.name(),
                    placement.skip
                );
            }
            if placement.skip < frames {
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    out(Samples::Silence(frames - placement.skip));
                } else {
                    // SAFETY: WASAPI hands `frames` frames of interleaved f32
                    // stereo (the format asked for), valid until
                    // ReleaseBuffer; [f32; 2] has the alignment of f32.
                    let samples = unsafe {
                        std::slice::from_raw_parts(data.cast::<[f32; CHANNELS]>(), frames)
                    };
                    out(Samples::Data(&samples[placement.skip..]));
                }
            }
            // SAFETY: releases what GetBuffer returned.
            endpoint.check(unsafe { self.capture.ReleaseBuffer(count) })?;
        }
    }
}

impl Drop for WasapiSource {
    fn drop(&mut self) {
        // SAFETY: valid client and handles, each released once; the stream
        // is stopped before its event is closed.
        unsafe {
            let _ = self.client.Stop();
            let _ = CloseHandle(self.event);
            if let Some(task) = self.mmcss {
                let _ = AvRevertMmThreadCharacteristics(task);
            }
        }
    }
}

/// Now, in 100 ns units of QPC: the clock of WASAPI timestamps and of WGC
/// frame times.
pub fn qpc_100ns() -> i64 {
    static QPC_FREQ: OnceLock<i64> = OnceLock::new();
    let frequency = *QPC_FREQ.get_or_init(|| {
        let mut freq = 0;
        // SAFETY: valid out-pointer; QueryPerformanceFrequency never fails on Windows XP+.
        unsafe {
            let _ = QueryPerformanceFrequency(&mut freq);
        }
        freq.max(1)
    });
    let mut now = 0;
    // SAFETY: valid out-pointer; QueryPerformanceCounter never fails on Windows XP+.
    unsafe {
        let _ = QueryPerformanceCounter(&mut now);
    }
    (i128::from(now) * 10_000_000 / i128::from(frequency)) as i64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeline::TOLERANCE;

    /// Captures 500 ms and checks the samples handed out cover the time
    /// since the origin, less what WASAPI may still hold.
    fn capture(endpoint: Endpoint) {
        let origin = qpc_100ns();
        let mut source = match WasapiSource::open(endpoint, origin) {
            Err(AudioError::NoDevice(_)) if endpoint == Endpoint::Microphone => return,
            source => source.unwrap(),
        };
        let mut total = 0;
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(500) {
            source
                .read(Duration::from_millis(20), &mut |samples| {
                    total += match samples {
                        Samples::Data(data) => data.len(),
                        Samples::Silence(count) => count,
                    } as i64;
                })
                .unwrap();
        }
        let elapsed = (qpc_100ns() - origin) * i64::from(SAMPLE_RATE) / 10_000_000;
        let held = (BUFFER_100NS + IN_FLIGHT_100NS) * i64::from(SAMPLE_RATE) / 10_000_000;
        assert!(
            total <= elapsed + TOLERANCE && total >= elapsed - held,
            "{}: {total} samples in {elapsed}",
            source.name()
        );
    }

    #[test]
    #[ignore = "needs an audio output device"]
    fn captures_the_system_audio_on_the_timeline() {
        capture(Endpoint::System);
    }

    #[test]
    #[ignore = "needs an audio input device, if any"]
    fn captures_the_microphone_on_the_timeline() {
        capture(Endpoint::Microphone);
    }
}

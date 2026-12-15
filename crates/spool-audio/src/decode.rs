//! Reads the audio tracks of a file back as samples, decoded by Media
//! Foundation's AAC decoder: what a clip's mix track is made from
//! ([ADR-0024](../../docs/adr/0024-mix-track.md)). Off the critical path:
//! it runs when a clip is saved.

use std::path::Path;

use windows::Win32::Media::MediaFoundation::{
    IMFSample, IMFSourceReader, MF_E_INVALIDSTREAMNUMBER, MF_MT_AUDIO_NUM_CHANNELS,
    MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_SOURCE_READER_ALL_STREAMS,
    MF_SOURCE_READERF_ENDOFSTREAM, MF_VERSION, MFAudioFormat_Float, MFCreateMediaType,
    MFCreateSourceReaderFromURL, MFMediaType_Audio, MFSTARTUP_NOSOCKET, MFShutdown, MFStartup,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::core::HSTRING;

use crate::{CHANNELS, SAMPLE_RATE};

/// Every audio track of the file at `path`, in stream order, decoded to 48 kHz
/// stereo: sample `n` of a track is the instant `n / 48000` of the file, any
/// gap before its first packet filled with silence.
pub fn read_tracks(path: &Path) -> windows::core::Result<Vec<Vec<[f32; CHANNELS]>>> {
    let _media = Media::start()?;
    let url = HSTRING::from(path.as_os_str());
    let mut tracks = Vec::new();
    for stream in 0.. {
        // SAFETY: plain Media Foundation calls; every out-pointer lives for
        // its call.
        let reader = unsafe { MFCreateSourceReaderFromURL(&url, None)? };
        // SAFETY: as above.
        let native = match unsafe { reader.GetNativeMediaType(stream, 0) } {
            Ok(native) => native,
            Err(e) if e.code() == MF_E_INVALIDSTREAMNUMBER => break,
            Err(e) => return Err(e),
        };
        // SAFETY: as above.
        if unsafe { native.GetGUID(&MF_MT_MAJOR_TYPE)? } != MFMediaType_Audio {
            continue;
        }
        tracks.push(read(&reader, stream)?);
    }
    Ok(tracks)
}

/// Decodes `stream` of `reader` to the end.
fn read(reader: &IMFSourceReader, stream: u32) -> windows::core::Result<Vec<[f32; CHANNELS]>> {
    let mut samples: Vec<[f32; CHANNELS]> = Vec::new();
    // SAFETY: plain Media Foundation calls; every out-pointer lives for its call.
    unsafe {
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(stream, true)?;
        let output = MFCreateMediaType()?;
        output.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        output.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)?;
        output.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, CHANNELS as u32)?;
        output.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, SAMPLE_RATE)?;
        reader.SetCurrentMediaType(stream, None, &output)?;
        loop {
            let (mut flags, mut time, mut sample): (u32, i64, Option<IMFSample>) = (0, 0, None);
            reader.ReadSample(
                stream,
                0,
                None,
                Some(&mut flags),
                Some(&mut time),
                Some(&mut sample),
            )?;
            if let Some(sample) = sample {
                let at = usize::try_from(time * i64::from(SAMPLE_RATE) / 10_000_000).unwrap_or(0);
                place(&sample, at, &mut samples)?;
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok(samples);
            }
        }
    }
}

/// Writes the interleaved float samples of `sample` into `samples` from `at`.
fn place(
    sample: &IMFSample,
    at: usize,
    samples: &mut Vec<[f32; CHANNELS]>,
) -> windows::core::Result<()> {
    // SAFETY: the buffer is locked while `len` bytes are read from `data`:
    // float samples, interleaved, as the output type asks; `read_unaligned`
    // makes no assumption on the alignment of the bytes.
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let (mut data, mut len) = (std::ptr::null_mut(), 0);
        buffer.Lock(&mut data, None, Some(&mut len))?;
        let count = len as usize / size_of::<[f32; CHANNELS]>();
        if samples.len() < at + count {
            samples.resize(at + count, [0.0; CHANNELS]);
        }
        let frames = data.cast::<[f32; CHANNELS]>();
        for (i, out) in samples[at..at + count].iter_mut().enumerate() {
            *out = frames.add(i).read_unaligned();
        }
        buffer.Unlock()?;
    }
    Ok(())
}

/// Media Foundation (and COM) started on this thread for as long as it lives.
struct Media {
    com: bool,
}

impl Media {
    fn start() -> windows::core::Result<Self> {
        // SAFETY: COM on this thread, released in `drop` if this call took it.
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        let media = Self { com };
        // SAFETY: balanced by MFShutdown in `drop`.
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET)? };
        Ok(media)
    }
}

impl Drop for Media {
    fn drop(&mut self) {
        // SAFETY: balances MFStartup and the successful CoInitializeEx of
        // `start`; the Media Foundation objects are released by then.
        unsafe {
            let _ = MFShutdown();
            if self.com {
                CoUninitialize();
            }
        }
    }
}

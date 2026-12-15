//! Reads the audio tracks of a file back as samples, decoded by Media
//! Foundation's AAC decoder: what a clip's mix track is made from
//! ([ADR-0024](../../docs/adr/0024-mix-track.md)). Off the critical path:
//! it runs when a clip is saved.

use std::path::Path;

use windows::Win32::Media::MediaFoundation::{
    IMFSample, IMFSourceReader, MF_E_INVALIDSTREAMNUMBER, MF_MT_AUDIO_NUM_CHANNELS,
    MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_SOURCE_READER_ALL_STREAMS,
    MF_SOURCE_READER_ANY_STREAM, MF_SOURCE_READERF_ENDOFSTREAM, MF_VERSION, MFAudioFormat_Float,
    MFCreateMediaType, MFCreateSourceReaderFromURL, MFMediaType_Audio, MFSTARTUP_NOSOCKET,
    MFShutdown, MFStartup,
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

/// Decodes every audio track of `path` in a single sequential pass through one
/// `IMFSourceReader`, summing them in place into a single 48 kHz stereo buffer
/// clamped to `[-1.0, 1.0]`.
pub fn mix_tracks(path: &Path) -> windows::core::Result<Vec<[f32; CHANNELS]>> {
    let _media = Media::start()?;
    let url = HSTRING::from(path.as_os_str());
    let mut sum: Vec<[f32; CHANNELS]> = Vec::new();
    // SAFETY: plain Media Foundation calls; every out-pointer lives for its call.
    unsafe {
        let reader = MFCreateSourceReaderFromURL(&url, None)?;
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        let mut active = 0usize;
        for stream in 0u32.. {
            let native = match reader.GetNativeMediaType(stream, 0) {
                Ok(native) => native,
                Err(e) if e.code() == MF_E_INVALIDSTREAMNUMBER => break,
                Err(e) => return Err(e),
            };
            if native.GetGUID(&MF_MT_MAJOR_TYPE)? != MFMediaType_Audio {
                continue;
            }
            reader.SetStreamSelection(stream, true)?;
            let output = MFCreateMediaType()?;
            output.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            output.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)?;
            output.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, CHANNELS as u32)?;
            output.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, SAMPLE_RATE)?;
            reader.SetCurrentMediaType(stream, None, &output)?;
            active += 1;
        }
        if active == 0 {
            return Ok(sum);
        }
        let mut ended = std::collections::HashSet::with_capacity(active);
        while ended.len() < active {
            let (mut stream_idx, mut flags, mut time, mut sample): (
                u32,
                u32,
                i64,
                Option<IMFSample>,
            ) = (0, 0, 0, None);
            reader.ReadSample(
                MF_SOURCE_READER_ANY_STREAM.0 as u32,
                0,
                Some(&mut stream_idx),
                Some(&mut flags),
                Some(&mut time),
                Some(&mut sample),
            )?;
            if let Some(sample) = sample {
                let at = sample_index(time);
                accumulate(&sample, at, &mut sum)?;
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                ended.insert(stream_idx);
            }
        }
    }
    for sample in &mut sum {
        *sample = sample.map(|v| v.clamp(-1.0, 1.0));
    }
    Ok(sum)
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
                let at = sample_index(time);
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

/// Adds the interleaved float samples of `sample` into `samples` from `at`.
fn accumulate(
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
            let s = frames.add(i).read_unaligned();
            out[0] += s[0];
            out[1] += s[1];
        }
        buffer.Unlock()?;
    }
    Ok(())
}

/// Converts a Media Foundation timestamp (100 ns ticks) to the nearest 48 kHz
/// sample index. Truncating integer division loses 1 sample on every 3rd
/// 1024-sample AAC frame (213,333.33... ticks), causing a 15.625 Hz click.
fn sample_index(time_100ns: i64) -> usize {
    if time_100ns <= 0 {
        return 0;
    }
    let ticks = i128::from(time_100ns);
    let rounded = (ticks * i128::from(SAMPLE_RATE) + 5_000_000) / 10_000_000;
    usize::try_from(rounded).unwrap_or(0)
}

/// Media Foundation (and COM) started on this thread for as long as it lives.
struct Media {
    com: bool,
}

impl Media {
    fn start() -> windows::core::Result<Self> {
        // SAFETY: COM on this thread, released on error or in `drop` if this
        // call took it.
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        // SAFETY: balanced by MFShutdown in `drop` only after MFStartup succeeds.
        if let Err(e) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) } {
            if com {
                // SAFETY: balances the successful CoInitializeEx above.
                unsafe { CoUninitialize() };
            }
            return Err(e);
        }
        Ok(Self { com })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_index_rounds_aac_frame_timestamps_without_drift() {
        // 1024 samples at 48 kHz = 213,333.333... 100ns ticks.
        // Media Foundation reports truncated 100ns timestamps.
        for frame in 0..1000_i64 {
            let expected = (frame * 1024) as usize;
            let truncated_hns = frame * 1024 * 10_000_000 / i64::from(SAMPLE_RATE);
            assert_eq!(sample_index(truncated_hns), expected, "frame {frame}");
        }
        assert_eq!(sample_index(-1000), 0);
        assert_eq!(sample_index(0), 0);
    }
}

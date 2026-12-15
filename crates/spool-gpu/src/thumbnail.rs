//! Thumbnails (LIB-03): one frame of a clip, decoded on the GPU (DXVA) and
//! scaled by Media Foundation, then written as a JPEG by the Windows Imaging
//! Component ([ADR-0018](../../docs/adr/0018-thumbnails.md)).

use std::mem::ManuallyDrop;
use std::path::Path;
use std::time::Duration;

use windows::Win32::Graphics::Direct3D11::ID3D11Multithread;
use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer, IMFAttributes, IMFDXGIDeviceManager, IMFSample, MF_MT_FRAME_SIZE,
    MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS,
    MF_SOURCE_READER_ALL_STREAMS, MF_SOURCE_READER_D3D_MANAGER,
    MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
    MF_SOURCE_READERF_ENDOFSTREAM, MF_VERSION, MFCreateAttributes, MFCreateDXGIDeviceManager,
    MFCreateMediaType, MFCreateSourceReaderFromURL, MFMediaType_Video, MFSTARTUP_NOSOCKET,
    MFShutdown, MFStartup, MFVideoFormat_RGB32,
};
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Variant::VT_I8;
use windows::core::{GUID, HSTRING, Interface};

use crate::d3d11::{GpuError, create_device};
use crate::screenshot::Image;

/// Makes thumbnails on one thread: Media Foundation started, and a D3D11
/// device its decoders share, so that each thumbnail only opens its clip.
pub struct Thumbnailer {
    manager: IMFDXGIDeviceManager,
    // Declared last, so dropped last: shuts Media Foundation down once the
    // device manager is released.
    _media: Media,
}

impl Thumbnailer {
    /// Decodes on the adapter at `adapter` (DXGI enumeration order).
    pub fn new(adapter: u32) -> Result<Self, GpuError> {
        let media = Media::start()?;
        let device = create_device(adapter)?;
        let mut token = 0;
        let mut manager = None;
        // SAFETY: valid device and out-pointers. Media Foundation calls the
        // device from its own threads: multithread protection is required.
        unsafe {
            let _ = device
                .cast::<ID3D11Multithread>()?
                .SetMultithreadProtected(true);
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
        }
        let manager = manager.ok_or_else(windows::core::Error::empty)?;
        // SAFETY: the token comes from the manager just created.
        unsafe { manager.ResetDevice(&device, token)? };
        Ok(Self {
            manager,
            _media: media,
        })
    }

    /// Writes the keyframe of `clip` at or before `at` to `out`, a JPEG at
    /// most `width` pixels wide with the clip's aspect ratio, atomically.
    /// Returns its size.
    pub fn save(
        &self,
        clip: &Path,
        at: Duration,
        width: u32,
        out: &Path,
    ) -> Result<(u32, u32), GpuError> {
        let image = self.decode(clip, at, width).map_err(|e| match e {
            DecodeError::NoFrame => GpuError::NoFrame(clip.to_owned()),
            DecodeError::Windows(source) => GpuError::Decode {
                path: clip.to_owned(),
                source,
            },
        })?;
        image.save_jpeg(out)?;
        Ok((image.width, image.height))
    }

    fn decode(&self, clip: &Path, at: Duration, width: u32) -> Result<Image, DecodeError> {
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        // SAFETY: plain Media Foundation calls; every out-pointer lives for
        // its call.
        let (sample, width, height) = unsafe {
            let mut attributes: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attributes, 3)?;
            let attributes = attributes.ok_or_else(windows::core::Error::empty)?;
            // Decoded on the GPU, then converted and scaled there too.
            attributes.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &self.manager)?;
            attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
            attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
            let reader =
                MFCreateSourceReaderFromURL(&HSTRING::from(clip.as_os_str()), &attributes)?;
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(stream, true)?;
            let (source_width, source_height) = unpack(
                reader
                    .GetNativeMediaType(stream, 0)?
                    .GetUINT64(&MF_MT_FRAME_SIZE)?,
            );
            let (width, height) = fit(source_width, source_height, width);
            let output = MFCreateMediaType()?;
            output.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            output.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            output.SetUINT64(&MF_MT_FRAME_SIZE, pack(width, height))?;
            reader.SetCurrentMediaType(stream, None, &output)?;
            if !at.is_zero() {
                // Lands on the keyframe at or before `at`: no frame to decode
                // and throw away after it.
                reader.SetCurrentPosition(&GUID::zeroed(), &position(at))?;
            }
            let sample = loop {
                let (mut flags, mut sample): (u32, Option<IMFSample>) = (0, None);
                reader.ReadSample(stream, 0, None, Some(&mut flags), None, Some(&mut sample))?;
                if let Some(sample) = sample {
                    break sample;
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    return Err(DecodeError::NoFrame);
                }
            };
            (sample, width, height)
        };
        Ok(Image {
            width,
            height,
            bgra: read(&sample, width, height)?,
        })
    }
}

enum DecodeError {
    NoFrame,
    Windows(windows::core::Error),
}

impl From<windows::core::Error> for DecodeError {
    fn from(e: windows::core::Error) -> Self {
        Self::Windows(e)
    }
}

/// COM and Media Foundation, started on this thread until dropped.
pub(crate) struct Media {
    com: bool,
}

impl Media {
    pub(crate) fn start() -> Result<Self, GpuError> {
        // SAFETY: COM on this thread, released on error or in `drop` if this
        // call took it.
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        // SAFETY: balanced by MFShutdown in `drop` only after MFStartup succeeds.
        if let Err(e) = unsafe { MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) } {
            if com {
                // SAFETY: balances the successful CoInitializeEx above.
                unsafe { CoUninitialize() };
            }
            return Err(e.into());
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

/// The sample's `height` rows of `width` BGRX pixels, top row first.
fn read(sample: &IMFSample, width: u32, height: u32) -> windows::core::Result<Vec<u8>> {
    let row = width as usize * 4;
    let mut bgra = Vec::with_capacity(row * height as usize);
    // SAFETY: the buffer is locked while its rows are read: `height` rows of
    // `row` bytes, `pitch` bytes apart from `scanline` (negative when the
    // image is stored bottom-up).
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?.cast::<IMF2DBuffer>()?;
        let (mut scanline, mut pitch) = (std::ptr::null_mut(), 0);
        buffer.Lock2D(&mut scanline, &mut pitch)?;
        for y in 0..height as isize {
            let line = scanline.offset(y * pitch as isize);
            bgra.extend_from_slice(std::slice::from_raw_parts(line, row));
        }
        buffer.Unlock2D()?;
    }
    Ok(bgra)
}

/// A `width` × `height` image scaled to at most `max` pixels wide.
fn fit(width: u32, height: u32, max: u32) -> (u32, u32) {
    if width <= max || width == 0 {
        return (width, height);
    }
    let scaled = (u64::from(height) * u64::from(max) + u64::from(width) / 2) / u64::from(width);
    (max, u32::try_from(scaled).unwrap_or(u32::MAX).max(1))
}

/// Media Foundation's frame size attribute: width high, height low.
pub(crate) fn pack(width: u32, height: u32) -> u64 {
    (u64::from(width) << 32) | u64::from(height)
}

pub(crate) fn unpack(size: u64) -> (u32, u32) {
    ((size >> 32) as u32, size as u32)
}

/// `at` in 100 ns units, as SetCurrentPosition takes it.
fn position(at: Duration) -> PROPVARIANT {
    let hns = i64::try_from(at.as_nanos() / 100).unwrap_or(i64::MAX);
    PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_I8,
                Anonymous: PROPVARIANT_0_0_0 { hVal: hns },
                ..Default::default()
            }),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fits_the_width_keeping_the_aspect_ratio() {
        assert_eq!(fit(1920, 1080, 480), (480, 270));
        assert_eq!(fit(3440, 1440, 480), (480, 201));
        assert_eq!(fit(320, 240, 480), (320, 240));
        assert_eq!(fit(10_000, 1, 480), (480, 1));
        assert_eq!(unpack(pack(1920, 1080)), (1920, 1080));
    }
}

//! Exports (EDT-03): every frame of a clip, decoded on the GPU (DXVA), then
//! converted to BGRA and scaled there by Media Foundation, as the D3D11
//! texture the encoder takes ([ADR-0023](../../docs/adr/0023-export-decoding.md)).

use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_P010, DXGI_SAMPLE_DESC,
};
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFDXGIBuffer, IMFDXGIDeviceManager, IMFSample, IMFSourceReader,
    MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_MT_TRANSFER_FUNCTION,
    MF_MT_VIDEO_PRIMARIES, MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, MF_SOURCE_READER_ALL_STREAMS,
    MF_SOURCE_READER_D3D_MANAGER, MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_SOURCE_READERF_ENDOFSTREAM, MFCreateAttributes,
    MFCreateDXGIDeviceManager, MFCreateMediaType, MFCreateSourceReaderFromURL, MFMediaType_Video,
    MFVideoFormat_ARGB32, MFVideoFormat_P010, MFVideoPrimaries_BT2020, MFVideoTransFunc_2084,
    MFVideoTransFunc_HLG,
};
use windows::core::{HSTRING, Interface};

use crate::d3d11::GpuError;
use crate::thumbnail::{Media, pack, unpack};

/// The video of a clip, as it is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    /// Frames per second, as a fraction: numerator, denominator.
    pub frame_rate: (u32, u32),
    /// True when the stored stream carries HDR transfer/primaries (BT.2020 PQ
    /// or HLG, CAP-06/CAP-07).
    pub hdr: bool,
}

/// Reads the frames of one clip, in presentation order.
pub struct FrameReader {
    path: PathBuf,
    reader: IMFSourceReader,
    context: ID3D11DeviceContext,
    frame: ID3D11Texture2D,
    info: VideoInfo,
    /// True when decoded frames are 10-bit `DXGI_FORMAT_P010` (HDR) instead of
    /// 8-bit `DXGI_FORMAT_B8G8R8A8_UNORM` (SDR).
    p010: bool,
    _manager: IMFDXGIDeviceManager,
    // Declared last, so dropped last: shuts Media Foundation down once the
    // reader and the device manager are released.
    _media: Media,
}

impl FrameReader {
    /// Opens the video of `clip`, decoded on `device`: the device the
    /// encoder uses, so that frames never leave the GPU. `size` gets the
    /// video as stored and returns the size of the frames to read.
    ///
    /// When `prefer_p010_for_hdr` is `true` and the clip is HDR, decodes
    /// directly to 10-bit `DXGI_FORMAT_P010` so the caller can tone-map
    /// HDR → SDR on the GPU without losing 10-bit precision (CAP-07).
    pub fn open(
        device: &ID3D11Device,
        clip: &Path,
        size: impl FnOnce(VideoInfo) -> (u32, u32),
    ) -> Result<Self, GpuError> {
        Self::open_with_options(device, clip, true, size)
    }

    /// Like [`Self::open`], with control over whether HDR clips decode to
    /// 10-bit `P010` (for GPU HDR → SDR tone-mapping, CAP-07) or 8-bit BGRA.
    pub fn open_with_options(
        device: &ID3D11Device,
        clip: &Path,
        prefer_p010_for_hdr: bool,
        size: impl FnOnce(VideoInfo) -> (u32, u32),
    ) -> Result<Self, GpuError> {
        let media = Media::start()?;
        let failed = |source| GpuError::Decode {
            path: clip.to_owned(),
            source,
        };
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        // SAFETY: plain D3D11 and Media Foundation calls; every out-pointer
        // lives for its call. Media Foundation calls the device from its own
        // threads: multithread protection is required.
        let (reader, manager, info, (width, height), p010) = unsafe {
            let _ = device
                .cast::<ID3D11Multithread>()?
                .SetMultithreadProtected(true);
            let (mut token, mut manager) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager: IMFDXGIDeviceManager = manager.ok_or_else(windows::core::Error::empty)?;
            manager.ResetDevice(device, token)?;

            let open = || -> windows::core::Result<_> {
                let mut attributes: Option<IMFAttributes> = None;
                MFCreateAttributes(&mut attributes, 3)?;
                let attributes = attributes.ok_or_else(windows::core::Error::empty)?;
                attributes.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &manager)?;
                attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
                attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
                let reader =
                    MFCreateSourceReaderFromURL(&HSTRING::from(clip.as_os_str()), &attributes)?;
                reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
                reader.SetStreamSelection(stream, true)?;
                let native = reader.GetNativeMediaType(stream, 0)?;
                let (width, height) = unpack(native.GetUINT64(&MF_MT_FRAME_SIZE)?);
                let frame_rate = unpack(native.GetUINT64(&MF_MT_FRAME_RATE)?);
                let trc = native.GetUINT32(&MF_MT_TRANSFER_FUNCTION).unwrap_or(0);
                let primaries = native.GetUINT32(&MF_MT_VIDEO_PRIMARIES).unwrap_or(0);
                let hdr = trc == MFVideoTransFunc_2084.0 as u32
                    || trc == MFVideoTransFunc_HLG.0 as u32
                    || primaries == MFVideoPrimaries_BT2020.0 as u32;
                Ok((reader, frame_rate, width, height, hdr))
            };
            let (reader, frame_rate, width, height, hdr) = open().map_err(failed)?;
            let info = VideoInfo {
                width,
                height,
                frame_rate,
                hdr,
            };
            let out = size(info);
            // For HDR clips, prefer native 10-bit P010 output so the GPU video
            // processor can tone-map BT.2020 PQ → BT.709 SDR accurately (CAP-07).
            let mut use_p010 = false;
            if hdr && prefer_p010_for_hdr {
                let p010_type = MFCreateMediaType()?;
                p010_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                p010_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_P010)?;
                p010_type.SetUINT64(&MF_MT_FRAME_SIZE, pack(out.0, out.1))?;
                if reader.SetCurrentMediaType(stream, None, &p010_type).is_ok() {
                    use_p010 = true;
                }
            }
            if !use_p010 {
                let output = MFCreateMediaType()?;
                output.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                // BGRA, what the capture hands the encoder.
                output.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_ARGB32)?;
                output.SetUINT64(&MF_MT_FRAME_SIZE, pack(out.0, out.1))?;
                reader
                    .SetCurrentMediaType(stream, None, &output)
                    .map_err(failed)?;
            }
            (reader, manager, info, out, use_p010)
        };
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: if p010 {
                DXGI_FORMAT_P010
            } else {
                DXGI_FORMAT_B8G8R8A8_UNORM
            },
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut frame = None;
        // SAFETY: valid descriptor and out-pointer.
        let context = unsafe {
            device.CreateTexture2D(&desc, None, Some(&mut frame))?;
            device.GetImmediateContext()?
        };
        Ok(Self {
            path: clip.to_owned(),
            reader,
            context,
            frame: frame.ok_or_else(windows::core::Error::empty)?,
            info,
            p010,
            _manager: manager,
            _media: media,
        })
    }

    /// The video as stored.
    pub fn info(&self) -> VideoInfo {
        self.info
    }

    /// True when decoded textures are 10-bit `DXGI_FORMAT_P010` (HDR).
    pub fn is_p010(&self) -> bool {
        self.p010
    }

    /// The next frame and its time in the clip, or `None` at the end. The
    /// texture is overwritten by the next call.
    pub fn next_frame(&mut self) -> Result<Option<(Duration, &ID3D11Texture2D)>, GpuError> {
        let failed = |source| GpuError::Decode {
            path: self.path.clone(),
            source,
        };
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        loop {
            let (mut flags, mut time, mut sample): (u32, i64, Option<IMFSample>) = (0, 0, None);
            // SAFETY: every out-pointer lives for the call.
            unsafe {
                self.reader.ReadSample(
                    stream,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut time),
                    Some(&mut sample),
                )
            }
            .map_err(failed)?;
            if let Some(sample) = sample {
                self.copy(&sample).map_err(failed)?;
                let time = Duration::from_nanos(u64::try_from(time).unwrap_or(0) * 100);
                return Ok(Some((time, &self.frame)));
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                return Ok(None);
            }
        }
    }

    /// Copies the decoded frame into `frame`, on the GPU: Media Foundation
    /// takes its texture back for the next frame.
    fn copy(&self, sample: &IMFSample) -> windows::core::Result<()> {
        // SAFETY: the sample's buffer is a D3D11 texture (the reader decodes
        // on our device manager); GetResource hands over a reference that
        // `from_raw` takes. Both textures are B8G8R8A8 of the output size.
        unsafe {
            let buffer = sample.GetBufferByIndex(0)?.cast::<IMFDXGIBuffer>()?;
            let mut raw = std::ptr::null_mut();
            buffer.GetResource(&ID3D11Texture2D::IID, &mut raw)?;
            let texture = ID3D11Texture2D::from_raw(raw);
            let index = buffer.GetSubresourceIndex()?;
            self.context
                .CopySubresourceRegion(&self.frame, 0, 0, 0, 0, &texture, index, None);
        }
        Ok(())
    }
}

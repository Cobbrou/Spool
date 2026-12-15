//! FFmpeg video encoders (H.264, HEVC, AV1) fed with D3D11 textures, from
//! phase 0 spike 2 (`tools/spike-wgc`).
//!
//! FFmpeg's D3D11VA device wraps the capture device (no second device, no
//! copy between devices). Each frame is converted BGRA → NV12 by
//! [`Nv12Converter`] straight into a surface of FFmpeg's pool, which goes to
//! the encoder of the device's GPU as is (`*_nvenc`, `*_amf`) or mapped
//! without copy into a derived QSV pool (`*_qsv`). If HEVC (ENC-06) or AV1
//! (ENC-07) cannot open on this GPU, the encoder falls back to hardware H.264
//! first, then `libx264` on the CPU (ENC-04). CBR, VBR or CQP (ENC-08), 1 s
//! GOP, no B-frames, global headers in the stream parameters: packets can be
//! cut on any keyframe and remuxed.
//!
//! The frames and the packet are allocated once and reused.

use std::ffi::{CStr, CString, c_void};
use std::ptr::{self, NonNull};

use rsmpeg::avcodec::{AVCodec, AVCodecContext, AVCodecParameters, AVPacket};
use rsmpeg::avutil::{AVDictionary, AVFrame, AVHWDeviceContext, AVHWFramesContext, ra};
use rsmpeg::error::RsmpegError;
use rsmpeg::ffi;
pub use spool_core::config::VideoCodec;
use spool_gpu::d3d11::{ColorMode, GpuError, Nv12Converter};
use thiserror::Error;
use tracing::{info, warn};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, ID3D11Device, ID3D11Multithread, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::core::Interface;

#[derive(Debug, Error)]
pub enum EncodeError {
    #[error("invalid video size {width}x{height}: width and height must be even and non-zero")]
    Size { width: u32, height: u32 },
    #[error("invalid frame rate: it must be at least 1 fps")]
    Fps,
    #[error("invalid bitrate: it must be at least 1 kb/s")]
    Bitrate,
    #[error("invalid quantizer {0}: it must be between 0 and 51")]
    Qp(u8),
    #[error(
        "this GPU (PCI vendor {vendor:#06x}) has no supported hardware encoder, only NVIDIA, AMD and Intel GPUs do: check the `adapter` setting"
    )]
    NoHardwareEncoder { vendor: u32 },
    #[error("the bundled FFmpeg lacks the {0} encoder: reinstall Spool")]
    Missing(&'static str),
    #[error("cannot open the {encoder} encoder ({source}): updating the graphics driver may help")]
    Open {
        encoder: &'static str,
        source: RsmpegError,
    },
    #[error("encoding failed in {call}: FFmpeg error {code}")]
    Call { call: &'static str, code: i32 },
    #[error("encoding failed: {0}")]
    Ffmpeg(#[from] RsmpegError),
    #[error(transparent)]
    Gpu(#[from] GpuError),
    #[error("video encoding failed: {0}")]
    Windows(#[from] windows::core::Error),
}

/// Color space pipeline of the encoder (CAP-06 HDR capture, CAP-07 HDR → SDR
/// tone-mapping).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorPipeline {
    /// SDR BGRA input → 8-bit NV12 BT.709 output.
    #[default]
    Sdr,
    /// HDR linear scRGB FP16 input → 10-bit P010 BT.2020 PQ output (CAP-06).
    Hdr,
    /// HDR P010 (BT.2020 PQ) input → 10-bit P010 BT.2020 PQ output (LIB-10).
    HdrP010,
    /// HDR P010 (BT.2020 PQ) input → 8-bit NV12 BT.709 SDR output (CAP-07).
    ToneMapP010ToSdr,
    /// HDR linear scRGB FP16 input → 8-bit NV12 BT.709 SDR output (CAP-07).
    ToneMapFp16ToSdr,
}

impl ColorPipeline {
    const fn converter_mode(self) -> ColorMode {
        match self {
            Self::Sdr => ColorMode::SdrToNv12,
            Self::Hdr => ColorMode::HdrToP010,
            Self::HdrP010 => ColorMode::HdrP010ToP010,
            Self::ToneMapP010ToSdr => ColorMode::HdrP010ToSdrNv12,
            Self::ToneMapFp16ToSdr => ColorMode::HdrFp16ToSdrNv12,
        }
    }

    /// True when the encoded bitstream is 10-bit HDR (BT.2020 PQ).
    pub const fn is_hdr_output(self) -> bool {
        matches!(self, Self::Hdr | Self::HdrP010)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Settings {
    /// Output size; the input is scaled to it.
    pub width: u32,
    pub height: u32,
    /// Constant frame rate; the time base is 1/fps, one tick per frame.
    pub fps: u32,
    /// Requested video codec (ENC-05 H.264, ENC-06 HEVC, ENC-07 AV1).
    pub codec: VideoCodec,
    pub rate: RateControl,
    /// Color space / HDR pipeline (CAP-06, CAP-07).
    pub color: ColorPipeline,
}

/// Rate control (ENC-08).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RateControl {
    /// Constant bitrate, in bits per second: the steadiest buffer size.
    Cbr(i64),
    /// Variable bitrate: this average, in bits per second, with peaks up to
    /// 1.5 times it on busy scenes.
    Vbr(i64),
    /// Constant quantizer, 0 (best) to 51: constant quality, unbounded size.
    Cqp(u8),
}

impl RateControl {
    /// Target and maximum bitrates, in bits per second; 0 for CQP.
    fn bitrates(self) -> (i64, i64) {
        match self {
            Self::Cbr(bitrate) => (bitrate, bitrate),
            Self::Vbr(bitrate) => (bitrate, bitrate.saturating_mul(3) / 2),
            Self::Cqp(_) => (0, 0),
        }
    }
}

impl Settings {
    /// Rejects what NV12 or FFmpeg cannot take; returns the fps as FFmpeg's int.
    fn check(&self) -> Result<i32, EncodeError> {
        let (width, height) = (self.width, self.height);
        let even = |n: u32| n > 0 && n.is_multiple_of(2) && i32::try_from(n).is_ok();
        if !even(width) || !even(height) {
            return Err(EncodeError::Size { width, height });
        }
        match self.rate {
            RateControl::Cbr(bitrate) | RateControl::Vbr(bitrate) if bitrate < 1000 => {
                return Err(EncodeError::Bitrate);
            }
            RateControl::Cqp(qp) if qp > 51 => return Err(EncodeError::Qp(qp)),
            _ => {}
        }
        match i32::try_from(self.fps) {
            Ok(fps) if fps > 0 => Ok(fps),
            _ => Err(EncodeError::Fps),
        }
    }
}

/// An encoded packet, borrowed from the encoder until the callback returns.
/// Timestamps and duration are in the encoder's time base.
#[derive(Debug)]
pub struct EncodedPacket<'a> {
    pub pts: i64,
    pub dts: i64,
    pub duration: i64,
    pub keyframe: bool,
    pub data: &'a [u8],
}

/// `AVD3D11VADeviceContext` from libavutil/hwcontext_d3d11va.h (not in the bindings).
#[repr(C)]
struct AvD3d11vaDeviceContext {
    device: *mut c_void,
    device_context: *mut c_void,
    video_device: *mut c_void,
    video_context: *mut c_void,
    lock: Option<unsafe extern "C" fn(*mut c_void)>,
    unlock: Option<unsafe extern "C" fn(*mut c_void)>,
    lock_ctx: *mut c_void,
    bind_flags: u32,
    misc_flags: u32,
}

/// `AVD3D11VAFramesContext` from libavutil/hwcontext_d3d11va.h.
#[repr(C)]
struct AvD3d11vaFramesContext {
    texture: *mut c_void,
    bind_flags: u32,
    misc_flags: u32,
    texture_infos: *mut c_void,
}

/// The H.264 encoders: one per GPU vendor, and x264 on the CPU (ENC-04).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Backend {
    Nvidia,
    Amd,
    Intel,
    Software,
}

impl Backend {
    /// The hardware encoder of the adapter `device` runs on. It follows the
    /// adapter's vendor:
    /// opening another vendor's encoder on this device crashes inside FFmpeg
    /// (NVENC on an Intel device, FFmpeg 8.1).
    fn of(device: &ID3D11Device) -> Result<Self, EncodeError> {
        // SAFETY: plain getters on a valid device and its adapter.
        let id = unsafe {
            device
                .cast::<IDXGIDevice>()?
                .GetAdapter()?
                .GetDesc()?
                .VendorId
        };
        match id {
            0x10de => Ok(Self::Nvidia),
            0x1002 => Ok(Self::Amd),
            0x8086 => Ok(Self::Intel),
            vendor => Err(EncodeError::NoHardwareEncoder { vendor }),
        }
    }

    fn encoder(self, codec: VideoCodec) -> &'static CStr {
        match (self, codec) {
            (Self::Nvidia, VideoCodec::H264) => c"h264_nvenc",
            (Self::Nvidia, VideoCodec::Hevc) => c"hevc_nvenc",
            (Self::Nvidia, VideoCodec::Av1) => c"av1_nvenc",
            (Self::Amd, VideoCodec::H264) => c"h264_amf",
            (Self::Amd, VideoCodec::Hevc) => c"hevc_amf",
            (Self::Amd, VideoCodec::Av1) => c"av1_amf",
            (Self::Intel, VideoCodec::H264) => c"h264_qsv",
            (Self::Intel, VideoCodec::Hevc) => c"hevc_qsv",
            (Self::Intel, VideoCodec::Av1) => c"av1_qsv",
            // Software fallback is always x264 (H.264).
            (Self::Software, _) => c"libx264",
        }
    }

    fn name(self, codec: VideoCodec) -> &'static str {
        self.encoder(codec).to_str().unwrap_or_default()
    }
}

/// A hardware/software video encoder (ENC-05 H.264, ENC-06 HEVC, ENC-07 AV1)
/// on the capture device: NVENC, AMF or QSV, whichever matches the device's
/// GPU, falling back to hardware H.264 and finally x264 (ENC-04).
pub struct VideoEncoder {
    name: &'static str,
    video_codec: VideoCodec,
    color: ColorPipeline,
    converter: Nv12Converter,
    d3d_frames: AVHWFramesContext,
    /// Set for QSV: D3D11 frames are mapped into this derived QSV pool.
    qsv_frames: Option<AVHWFramesContext>,
    /// Set for x264: D3D11 frames are downloaded into this NV12 frame.
    cpu_frame: Option<AVFrame>,
    codec: AVCodecContext,
    parameters: AVCodecParameters,
    frame: AVFrame,
    mapped: AVFrame,
    packet: AVPacket,
}

/// Backwards-compatible alias for [`VideoEncoder`].
pub type H264Encoder = VideoEncoder;

impl VideoEncoder {
    /// Opens the hardware encoder of `device` (created by
    /// [`spool_gpu::d3d11::create_device`], on the encoder's GPU) for
    /// `settings.codec` and `settings.color`. When HDR is requested with H.264,
    /// upgrades to HEVC for 10-bit P010 encoding; when HEVC, AV1 or 10-bit HDR
    /// fails to open, falls back to hardware H.264 (tone-mapping to SDR if the
    /// input is HDR) before falling back to x264 on the CPU.
    pub fn new(device: &ID3D11Device, settings: &Settings) -> Result<Self, EncodeError> {
        settings.check()?;
        let sdr_fallback_color = match settings.color {
            ColorPipeline::Hdr => ColorPipeline::ToneMapFp16ToSdr,
            other => other,
        };
        let open_cpu = |reason: &EncodeError| {
            warn!("{reason}: encoding on the CPU with x264 instead, at a cost in game FPS");
            Self::open(
                device,
                settings,
                Backend::Software,
                VideoCodec::H264,
                sdr_fallback_color,
            )
        };
        let backend = match Backend::of(device) {
            Ok(b) => b,
            Err(e) => return open_cpu(&e),
        };

        if settings.color.is_hdr_output() {
            let hdr_codec = match settings.codec {
                VideoCodec::H264 => {
                    info!("HDR capture requires 10-bit encoding: upgrading H.264 to HEVC");
                    VideoCodec::Hevc
                }
                other => other,
            };
            let sdr_fallback = match settings.color {
                ColorPipeline::HdrP010 => ColorPipeline::ToneMapP010ToSdr,
                _ => ColorPipeline::ToneMapFp16ToSdr,
            };
            match Self::open(device, settings, backend, hdr_codec, settings.color) {
                Ok(enc) => return Ok(enc),
                Err(e) if hdr_codec == VideoCodec::Av1 => {
                    warn!("{e}: 10-bit AV1 HDR unavailable on this GPU, trying 10-bit HEVC HDR");
                    if let Ok(enc) =
                        Self::open(device, settings, backend, VideoCodec::Hevc, settings.color)
                    {
                        return Ok(enc);
                    }
                    warn!(
                        "10-bit HEVC HDR unavailable on this GPU, falling back to SDR tone-mapped H.264"
                    );
                }
                Err(e) => {
                    warn!(
                        "{e}: 10-bit {} HDR unavailable on this GPU, falling back to SDR tone-mapped H.264",
                        hdr_codec.as_str()
                    );
                }
            }
            return Self::open(device, settings, backend, VideoCodec::H264, sdr_fallback)
                .or_else(|e| open_cpu(&e));
        }

        match Self::open(device, settings, backend, settings.codec, settings.color) {
            Ok(enc) => Ok(enc),
            Err(e) if settings.codec != VideoCodec::H264 => {
                warn!(
                    "{e}: {} hardware encoding unavailable on this GPU, falling back to hardware H.264",
                    settings.codec.as_str()
                );
                Self::open(device, settings, backend, VideoCodec::H264, settings.color)
                    .or_else(|h264_err| open_cpu(&h264_err))
            }
            Err(e) => open_cpu(&e),
        }
    }

    /// Probes whether the hardware encoder for `device` and `codec` can be opened (ENC-09).
    pub(crate) fn probe_hardware(
        device: &ID3D11Device,
        codec: VideoCodec,
    ) -> Result<&'static str, EncodeError> {
        let backend = Backend::of(device)?;
        let probe_settings = Settings {
            width: 256,
            height: 144,
            fps: 30,
            codec,
            rate: RateControl::Vbr(1_000_000),
            color: ColorPipeline::Sdr,
        };
        let encoder = Self::open(device, &probe_settings, backend, codec, ColorPipeline::Sdr)?;
        Ok(encoder.name())
    }

    /// Reports whether the software fallback encoder (`libx264`) is present.
    pub(crate) fn has_software_encoder() -> bool {
        AVCodec::find_encoder_by_name(Backend::Software.encoder(VideoCodec::H264)).is_some()
    }

    fn open(
        device: &ID3D11Device,
        settings: &Settings,
        backend: Backend,
        video_codec: VideoCodec,
        color: ColorPipeline,
    ) -> Result<Self, EncodeError> {
        let fps_i32 = settings.check()?;
        let Settings {
            width,
            height,
            fps,
            rate,
            ..
        } = *settings;
        let (bitrate, max_rate) = rate.bitrates();
        let encoder = backend.name(video_codec);
        let qsv = backend == Backend::Intel;
        let software = backend == Backend::Software;
        let hdr_out = color.is_hdr_output();

        // The encoder (and QSV's runtime) use the immediate context from their
        // own threads.
        // SAFETY: plain flag on a valid device.
        let _ = unsafe {
            device
                .cast::<ID3D11Multithread>()?
                .SetMultithreadProtected(true)
        };

        let mut hw_device = AVHWDeviceContext::alloc(ffi::AV_HWDEVICE_TYPE_D3D11VA);
        // SAFETY: `data` of a D3D11VA device context buffer is an
        // AVHWDeviceContext whose `hwctx` is an AVD3D11VADeviceContext. FFmpeg
        // takes ownership of the reference we pass (Release on uninit).
        unsafe {
            let context = hw_device.data as *mut ffi::AVHWDeviceContext;
            let d3d = (*context).hwctx as *mut AvD3d11vaDeviceContext;
            (*d3d).device = device.clone().into_raw();
        }
        hw_device.init()?;

        let mut d3d_frames = hw_device.hwframe_ctx_alloc();
        {
            let frames = d3d_frames.data();
            frames.format = ffi::AV_PIX_FMT_D3D11;
            frames.sw_format = if hdr_out {
                ffi::AV_PIX_FMT_P010LE
            } else {
                ffi::AV_PIX_FMT_NV12
            };
            frames.width = width as i32;
            frames.height = height as i32;
            // Dynamic pool: one texture per surface, reused once the encoder
            // releases it. A fixed pool is a texture array, and NV12 texture
            // arrays bound as render targets fail with E_INVALIDARG (NVIDIA
            // and Intel drivers, phase 0).
            frames.initial_pool_size = 0;
            // SAFETY: `hwctx` of a D3D11VA frames context is an AVD3D11VAFramesContext.
            unsafe {
                let d3d = frames.hwctx as *mut AvD3d11vaFramesContext;
                // The converter renders into the pool's textures.
                (*d3d).bind_flags = D3D11_BIND_RENDER_TARGET.0 as u32;
            }
        }
        d3d_frames.init()?;

        let qsv_frames = if qsv {
            let qsv_device = hw_device.create_derived(ffi::AV_HWDEVICE_TYPE_QSV)?;
            let mut raw = ptr::null_mut();
            // SAFETY: valid device and frames contexts, valid out-pointer.
            let ret = unsafe {
                ffi::av_hwframe_ctx_create_derived(
                    &mut raw,
                    ffi::AV_PIX_FMT_QSV,
                    qsv_device.as_ptr() as *mut _,
                    d3d_frames.as_ptr() as *mut _,
                    0,
                )
            };
            let raw = NonNull::new(raw).ok_or(EncodeError::Call {
                call: "av_hwframe_ctx_create_derived",
                code: ret,
            })?;
            // SAFETY: av_hwframe_ctx_create_derived returned a new reference.
            Some(unsafe { AVHWFramesContext::from_raw(raw) })
        } else {
            None
        };

        let codec_def = AVCodec::find_encoder_by_name(backend.encoder(video_codec))
            .ok_or(EncodeError::Missing(encoder))?;
        let mut codec = AVCodecContext::new(&codec_def);
        codec.set_width(width as i32);
        codec.set_height(height as i32);
        codec.set_time_base(ra(1, fps_i32));
        codec.set_framerate(ra(fps_i32, 1));
        codec.set_bit_rate(bitrate);
        // Short GOP (1 s) for precise cuts without re-encoding (architecture §2.3).
        codec.set_gop_size(fps_i32);
        codec.set_max_b_frames(0);
        codec.set_pix_fmt(match backend {
            Backend::Intel => ffi::AV_PIX_FMT_QSV,
            Backend::Software => ffi::AV_PIX_FMT_NV12,
            _ => ffi::AV_PIX_FMT_D3D11,
        });
        // SAFETY: plain field writes on an allocated, not yet opened context.
        unsafe {
            let c = codec.as_mut_ptr();
            // 1 s of buffer at the peak rate. QSV picks its mode from these:
            // CBR when max = target, VBR when above, CQP with QSCALE (NVENC
            // warns about global_quality, AMF ignores it: they take options).
            (*c).rc_max_rate = max_rate;
            (*c).rc_buffer_size = i32::try_from(max_rate).unwrap_or(i32::MAX);
            if let (true, RateControl::Cqp(qp)) = (qsv, rate) {
                (*c).flags |= ffi::AV_CODEC_FLAG_QSCALE as i32;
                (*c).global_quality = i32::from(qp) * ffi::FF_QP2LAMBDA as i32;
            }
            // What the converter produces: BT.2020 PQ (10-bit HDR) or BT.709 (SDR).
            if hdr_out {
                (*c).colorspace = ffi::AVCOL_SPC_BT2020_NCL;
                (*c).color_primaries = ffi::AVCOL_PRI_BT2020;
                (*c).color_trc = ffi::AVCOL_TRC_SMPTE2084;
            } else {
                (*c).colorspace = ffi::AVCOL_SPC_BT709;
                (*c).color_primaries = ffi::AVCOL_PRI_BT709;
                (*c).color_trc = ffi::AVCOL_TRC_BT709;
            }
            (*c).color_range = ffi::AVCOL_RANGE_MPEG;
            // SPS/PPS in extradata: MP4 needs it, and clips remuxed from the
            // buffer get it from the stream parameters.
            (*c).flags |= ffi::AV_CODEC_FLAG_GLOBAL_HEADER as i32;
        }
        if !software {
            codec.set_hw_frames_ctx(qsv_frames.clone().unwrap_or_else(|| d3d_frames.clone()));
        }

        let mut options = match backend {
            Backend::Nvidia => AVDictionary::new(c"preset", c"p4", 0),
            Backend::Amd => AVDictionary::new(c"usage", c"lowlatency", 0),
            // QSV takes its mode from the context fields above.
            Backend::Intel => AVDictionary::new(c"preset", c"veryfast", 0),
            // The fastest presets keep the CPU, and the game, free.
            // ponytail: 4 threads, 1080p60 at 159 frames/s on a 16-thread
            // laptop CPU (measures_x264_at_1080p60); relative to the core
            // count if slow CPUs fall behind.
            Backend::Software => AVDictionary::new(c"preset", c"superfast", 0)
                .set(c"tune", c"zerolatency", 0)
                .set(c"threads", c"4", 0),
        };
        let (rc, qp_keys): (Option<&CStr>, &[&CStr]) = match (backend, rate) {
            (Backend::Intel, _) => (None, &[]),
            // Bitrates from the context fields above, like QSV.
            (Backend::Software, RateControl::Cqp(_)) => (None, &[c"qp"]),
            (Backend::Software, _) => (None, &[]),
            (_, RateControl::Cbr(_)) => (Some(c"cbr"), &[]),
            (Backend::Nvidia, RateControl::Vbr(_)) => (Some(c"vbr"), &[]),
            (_, RateControl::Vbr(_)) => (Some(c"vbr_peak"), &[]),
            (Backend::Nvidia, RateControl::Cqp(_)) => (Some(c"constqp"), &[c"qp"]),
            // No B-frames: no qp_b.
            (_, RateControl::Cqp(_)) => (Some(c"cqp"), &[c"qp_i", c"qp_p"]),
        };
        if let Some(rc) = rc {
            options = options.set(c"rc", rc, 0);
        }
        if hdr_out && video_codec == VideoCodec::Hevc {
            options = options.set(c"profile", c"main10", 0);
        }
        if let RateControl::Cqp(qp) = rate {
            // AV1 on NVENC and AMF takes qindex in 0..=255 (vs 0..=51 for
            // H.264/HEVC); scale linearly so the same config `qp` gives
            // comparable visual quality across codecs.
            let scaled_qp = match (backend, video_codec) {
                (Backend::Nvidia | Backend::Amd, VideoCodec::Av1) => u16::from(qp) * 5,
                _ => u16::from(qp),
            };
            // Digits hold no NUL: CString::new cannot fail.
            let qp = CString::new(scaled_qp.to_string()).unwrap_or_default();
            for key in qp_keys {
                options = options.set(key, &qp, 0);
            }
        }
        codec
            .open(Some(options))
            .map_err(|source| EncodeError::Open { encoder, source })?;
        let mut parameters = AVCodecParameters::new();
        parameters.from_context(&codec);
        let cpu_frame = if software {
            let mut frame = AVFrame::new();
            frame.set_format(ffi::AV_PIX_FMT_NV12);
            frame.set_width(width as i32);
            frame.set_height(height as i32);
            frame.get_buffer(0)?;
            Some(frame)
        } else {
            None
        };

        Ok(Self {
            name: encoder,
            video_codec,
            color,
            converter: Nv12Converter::new_with_mode(
                device,
                width,
                height,
                fps,
                color.converter_mode(),
            )?,
            d3d_frames,
            qsv_frames,
            cpu_frame,
            codec,
            parameters,
            frame: AVFrame::new(),
            mapped: AVFrame::new(),
            packet: AVPacket::new(),
        })
    }

    /// FFmpeg name of the encoder in use, e.g. `h264_nvenc`, `hevc_nvenc`, `av1_nvenc`.
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// The actual video codec opened (may be `VideoCodec::H264` if HEVC/AV1
    /// fell back on a GPU that does not support it).
    pub fn codec(&self) -> VideoCodec {
        self.video_codec
    }

    /// True when the encoder is outputting 10-bit HDR (BT.2020 PQ, CAP-06).
    pub fn is_hdr(&self) -> bool {
        self.color.is_hdr_output()
    }

    /// Stream parameters (codec, size, SPS/PPS) for the muxer.
    pub fn parameters(&self) -> &AVCodecParameters {
        &self.parameters
    }

    /// Time base of the packets: 1/fps.
    pub fn time_base(&self) -> ffi::AVRational {
        self.codec.time_base
    }

    /// Encodes `input` (BGRA, any size: scaled) as the frame at `pts` (in
    /// 1/fps) and hands the packets ready so far to `out`, in decoding order.
    /// Call it from the thread that owns the device's immediate context.
    pub fn encode(
        &mut self,
        input: &ID3D11Texture2D,
        pts: i64,
        out: &mut dyn FnMut(EncodedPacket<'_>),
    ) -> Result<(), EncodeError> {
        self.d3d_frames.get_buffer(&mut self.frame)?;
        let texture = self.frame.data[0] as *mut c_void;
        let slice = self.frame.data[1] as usize as u32;
        // SAFETY: for AV_PIX_FMT_D3D11 frames, data[0] is the pool's
        // ID3D11Texture2D, kept alive by the frame, and data[1] its slice.
        let surface =
            unsafe { ID3D11Texture2D::from_raw_borrowed(&texture) }.ok_or(EncodeError::Call {
                call: "av_hwframe_get_buffer",
                code: 0,
            })?;
        if let Err(e) = self.converter.convert(input, surface, slice) {
            self.unref_frames();
            return Err(e.into());
        }
        self.frame.set_pts(pts);

        let sent = match (&self.qsv_frames, &mut self.cpu_frame) {
            (None, None) => self.codec.send_frame(Some(&self.frame)),
            // ENC-04: a GPU → CPU copy of each frame, which only this fallback
            // makes (performance.md). FFmpeg reuses one staging texture, and
            // x264 copies the frame it is sent: `cpu` stays writable, so
            // make_writable allocates nothing.
            (None, Some(cpu)) => match cpu
                .make_writable()
                .and_then(|()| cpu.hwframe_transfer_data(&self.frame))
            {
                Ok(()) => {
                    cpu.set_pts(pts);
                    self.codec.send_frame(Some(cpu))
                }
                Err(e) => Err(e),
            },
            (Some(qsv_frames), _) => {
                // SAFETY: `mapped` is empty (unreferenced after each use); it
                // gets its own reference to the derived QSV pool, then maps
                // the D3D11 surface without copy.
                let ret = unsafe {
                    let m = self.mapped.as_mut_ptr();
                    (*m).format = ffi::AV_PIX_FMT_QSV;
                    (*m).hw_frames_ctx = ffi::av_buffer_ref(qsv_frames.as_ptr());
                    ffi::av_hwframe_map(m, self.frame.as_ptr(), ffi::AV_HWFRAME_MAP_DIRECT)
                };
                if ret < 0 {
                    self.unref_frames();
                    return Err(EncodeError::Call {
                        call: "av_hwframe_map",
                        code: ret,
                    });
                }
                self.mapped.set_pts(pts);
                self.codec.send_frame(Some(&self.mapped))
            }
        };
        // The encoder holds its own references: the surface returns to the
        // pool once it is done with it.
        self.unref_frames();
        sent?;
        drain(&mut self.codec, &mut self.packet, out)
    }

    /// Flushes the encoder: the last packets go to `out`. No frame can be
    /// encoded afterwards.
    pub fn flush(&mut self, out: &mut dyn FnMut(EncodedPacket<'_>)) -> Result<(), EncodeError> {
        match self.codec.send_frame(None) {
            Ok(()) | Err(RsmpegError::EncoderFlushedError) => {
                drain(&mut self.codec, &mut self.packet, out)
            }
            Err(e) => Err(e.into()),
        }
    }

    fn unref_frames(&mut self) {
        // SAFETY: both frames are ours; unref resets them to empty frames.
        unsafe {
            ffi::av_frame_unref(self.frame.as_mut_ptr());
            ffi::av_frame_unref(self.mapped.as_mut_ptr());
        }
    }
}

/// Hands every packet `codec` has ready to `out`, lent from `packet` (empty,
/// reused, so nothing is allocated), in decoding order.
pub(crate) fn drain(
    codec: &mut AVCodecContext,
    packet: &mut AVPacket,
    out: &mut dyn FnMut(EncodedPacket<'_>),
) -> Result<(), EncodeError> {
    loop {
        // SAFETY: open codec context and an empty packet we own.
        let ret = unsafe { ffi::avcodec_receive_packet(codec.as_mut_ptr(), packet.as_mut_ptr()) };
        if ret == ffi::AVERROR(ffi::EAGAIN) || ret == ffi::AVERROR_EOF {
            return Ok(());
        }
        if ret < 0 {
            return Err(EncodeError::Call {
                call: "avcodec_receive_packet",
                code: ret,
            });
        }
        let p = &**packet;
        let data = match usize::try_from(p.size) {
            Ok(size) if size > 0 && !p.data.is_null() => {
                // SAFETY: `data` points to `size` bytes owned by the packet,
                // valid until it is unreferenced below.
                unsafe { std::slice::from_raw_parts(p.data, size) }
            }
            _ => &[],
        };
        out(EncodedPacket {
            pts: p.pts,
            dts: p.dts,
            // Video at a constant frame rate: one tick of the time base.
            duration: p.duration.max(1),
            keyframe: p.flags & ffi::AV_PKT_FLAG_KEY as i32 != 0,
            data,
        });
        // SAFETY: the packet is ours and `data` is no longer borrowed.
        unsafe { ffi::av_packet_unref(packet.as_mut_ptr()) };
    }
}

#[cfg(test)]
mod tests {
    use spool_gpu::d3d11::create_device;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC,
        D3D11_USAGE_DEFAULT,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

    use super::*;

    const FPS: u32 = 60;

    fn settings() -> Settings {
        Settings {
            width: 320,
            height: 180,
            fps: FPS,
            codec: VideoCodec::H264,
            rate: RateControl::Cbr(2_000_000),
            color: ColorPipeline::Sdr,
        }
    }

    fn bgra_texture(device: &ID3D11Device, width: u32, height: u32) -> ID3D11Texture2D {
        // Gradients and 8×8 blocks of noise: detail, as in a game.
        let pixels: Vec<[u8; 4]> = (0..width * height)
            .map(|i| {
                let (x, y) = (i % width, i / width);
                let block = (x / 8).wrapping_mul(73_856_093) ^ (y / 8).wrapping_mul(19_349_663);
                [
                    (block >> 8) as u8,
                    ((x + y) % 256) as u8,
                    (y % 256) as u8,
                    255,
                ]
            })
            .collect();
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: width * 4,
            SysMemSlicePitch: 0,
        };
        let mut texture = None;
        // SAFETY: valid descriptor; `data` covers width × height BGRA pixels.
        unsafe {
            device
                .CreateTexture2D(&desc, Some(&data), Some(&mut texture))
                .unwrap()
        };
        texture.unwrap()
    }

    #[test]
    fn rejects_sizes_and_rates_the_encoder_cannot_take() {
        for (width, height) in [(0, 2), (3, 2), (2, 5), (1 << 31, 2)] {
            let mut s = settings();
            (s.width, s.height) = (width, height);
            assert!(matches!(s.check(), Err(EncodeError::Size { .. })));
        }
        for fps in [0, u32::MAX] {
            let s = Settings { fps, ..settings() };
            assert!(matches!(s.check(), Err(EncodeError::Fps)));
        }
        for (rate, error) in [
            (RateControl::Cbr(999), "bitrate"),
            (RateControl::Vbr(0), "bitrate"),
            (RateControl::Cqp(52), "quantizer 52"),
        ] {
            let s = Settings { rate, ..settings() };
            assert!(s.check().unwrap_err().to_string().contains(error));
        }
        assert_eq!(settings().check().unwrap(), 60);
    }

    #[test]
    fn vbr_peaks_at_one_and_a_half_times_its_average() {
        assert_eq!(RateControl::Cbr(8000).bitrates(), (8000, 8000));
        assert_eq!(RateControl::Vbr(8000).bitrates(), (8000, 12000));
        assert_eq!(RateControl::Cqp(23).bitrates(), (0, 0));
    }

    /// Encodes 2 s, in each rate control mode, with the hardware encoder of
    /// every adapter of this machine and with x264; at least one hardware
    /// encoder must open.
    #[test]
    #[ignore = "needs a GPU with a hardware encoder and FFmpeg's DLLs"]
    fn encodes_with_every_encoder_present() {
        let mut opened = Vec::new();
        for adapter in 0.. {
            let Ok(device) = create_device(adapter) else {
                break;
            };
            // A size other than the output's: the converter scales.
            let input = bgra_texture(&device, 640, 360);
            for backend in [Backend::of(&device).ok(), Some(Backend::Software)]
                .into_iter()
                .flatten()
            {
                let mut sizes = Vec::new();
                for rate in [
                    RateControl::Cbr(2_000_000),
                    RateControl::Vbr(2_000_000),
                    RateControl::Cqp(10),
                    RateControl::Cqp(45),
                ] {
                    let settings = Settings { rate, ..settings() };
                    // Basic Render has no video processor, hence no encoder.
                    let Ok(mut encoder) = VideoEncoder::open(
                        &device,
                        &settings,
                        backend,
                        VideoCodec::H264,
                        ColorPipeline::Sdr,
                    ) else {
                        break;
                    };
                    let name = encoder.name();
                    let mut packets = Vec::new();
                    let mut bytes = 0;
                    let mut out = |p: EncodedPacket<'_>| {
                        assert!(!p.data.is_empty());
                        bytes += p.data.len();
                        packets.push((p.pts, p.dts, p.keyframe));
                    };
                    for pts in 0..2 * i64::from(FPS) {
                        encoder.encode(&input, pts, &mut out).unwrap();
                    }
                    encoder.flush(&mut out).unwrap();

                    assert_eq!(packets.len(), 2 * FPS as usize, "{name} {rate:?}");
                    assert!(packets[0].2, "{name}: starts on a keyframe");
                    let keyframes: Vec<i64> = packets.iter().filter(|p| p.2).map(|p| p.0).collect();
                    assert_eq!(keyframes, [0, i64::from(FPS)], "{name}: 1 s GOP");
                    // No B-frames: decoding order is presentation order.
                    assert!(
                        packets
                            .windows(2)
                            .all(|w| w[0].0 < w[1].0 && w[0].1 < w[1].1)
                    );
                    assert!(!encoder.parameters().extradata.is_null(), "{name}: SPS/PPS");
                    opened.push(format!("{name} {rate:?} on adapter {adapter}: {bytes} B"));
                    sizes.push(bytes);
                }
                // The quantizer reaches the encoder: a low one costs more bytes.
                if let [_, _, fine, coarse] = sizes[..] {
                    assert!(fine > 2 * coarse, "{fine} B at QP 10, {coarse} B at QP 45");
                }
            }
        }
        eprintln!("encoded with: {opened:#?}");
        assert!(opened.iter().any(|o| o.starts_with("libx264")), "x264");
        assert!(
            opened.iter().any(|o| !o.starts_with("libx264")),
            "no hardware encoder opened"
        );
    }

    /// Measures x264 at 1080p60 on this CPU, on a detailed picture panning
    /// 16 pixels a frame: the fallback keeps up above 60 frames/s.
    #[test]
    #[ignore = "a measurement: needs a GPU and FFmpeg's DLLs, takes a few seconds"]
    fn measures_x264_at_1080p60() {
        let device = create_device(0).unwrap();
        let wide = bgra_texture(&device, 3840, 1080);
        let input = bgra_texture(&device, 1920, 1080);
        // SAFETY: plain getter on a valid device.
        let context = unsafe { device.GetImmediateContext() }.unwrap();
        let settings = Settings {
            width: 1920,
            height: 1080,
            fps: FPS,
            codec: VideoCodec::H264,
            rate: RateControl::Vbr(20_000_000),
            color: ColorPipeline::Sdr,
        };
        let mut encoder = VideoEncoder::open(
            &device,
            &settings,
            Backend::Software,
            VideoCodec::H264,
            ColorPipeline::Sdr,
        )
        .unwrap();
        let mut bytes = 0;
        let mut out = |p: EncodedPacket<'_>| bytes += p.data.len();
        let frames = 5 * i64::from(FPS);
        let start = std::time::Instant::now();
        for pts in 0..frames {
            let left = (pts as u32 * 16) % 1920;
            let pan = D3D11_BOX {
                left,
                top: 0,
                front: 0,
                right: left + 1920,
                bottom: 1080,
                back: 1,
            };
            // SAFETY: both textures are BGRA on `device`; `pan` lies within
            // `wide` and fits `input`.
            unsafe { context.CopySubresourceRegion(&input, 0, 0, 0, 0, &wide, 0, Some(&pan)) };
            encoder.encode(&input, pts, &mut out).unwrap();
        }
        encoder.flush(&mut out).unwrap();
        let seconds = start.elapsed().as_secs_f64();
        eprintln!(
            "x264 at 1080p, panning: {:.0} frames/s, {:.1} Mb/s",
            frames as f64 / seconds,
            bytes as f64 * 8.0 / 5e6
        );
    }

    #[test]
    fn maps_every_vendor_and_codec_to_the_right_ffmpeg_encoder() {
        assert_eq!(Backend::Nvidia.name(VideoCodec::H264), "h264_nvenc");
        assert_eq!(Backend::Nvidia.name(VideoCodec::Hevc), "hevc_nvenc");
        assert_eq!(Backend::Nvidia.name(VideoCodec::Av1), "av1_nvenc");
        assert_eq!(Backend::Amd.name(VideoCodec::H264), "h264_amf");
        assert_eq!(Backend::Amd.name(VideoCodec::Hevc), "hevc_amf");
        assert_eq!(Backend::Amd.name(VideoCodec::Av1), "av1_amf");
        assert_eq!(Backend::Intel.name(VideoCodec::H264), "h264_qsv");
        assert_eq!(Backend::Intel.name(VideoCodec::Hevc), "hevc_qsv");
        assert_eq!(Backend::Intel.name(VideoCodec::Av1), "av1_qsv");
        assert_eq!(Backend::Software.name(VideoCodec::H264), "libx264");
        assert_eq!(Backend::Software.name(VideoCodec::Hevc), "libx264");
        assert_eq!(Backend::Software.name(VideoCodec::Av1), "libx264");
    }
}

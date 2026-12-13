//! Phase 0, spike 2: captured D3D11 texture -> NV12 on the GPU -> FFmpeg
//! hardware encoder -> MP4, without any CPU copy of the frames.
//!
//! An encode thread ticks at a constant frame rate (architecture §2.1): on
//! every tick it converts the latest captured texture (duplicated if no new
//! frame arrived) into an NV12 frame of FFmpeg's D3D11 frame pool with
//! `ID3D11VideoProcessor`, hands it to the encoder (`h264_nvenc`, `h264_amf`
//! directly, `h264_qsv` through a mapped QSV frame) and muxes the packets.
//!
//! Spike 3: with `--buffer`, the packets go into a [`ReplayBuffer`] instead of
//! a file, and the `mux-writer` thread of [`super::clip`] saves clips from it.

use std::collections::HashMap;
use std::ffi::{CString, c_void};
use std::mem::ManuallyDrop;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use rsmpeg::avcodec::{AVCodec, AVCodecContext, AVCodecParameters};
use rsmpeg::avformat::AVFormatContextOutput;
use rsmpeg::avutil::{AVDictionary, AVFrame, AVHWDeviceContext, AVHWFramesContext, ra};
use rsmpeg::error::RsmpegError;
use rsmpeg::ffi;
use spool_buffer::{Packet, ReplayBuffer};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_TEX2D_ARRAY_VPOV, D3D11_TEX2D_VPIV,
    D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, D3D11_VIDEO_PROCESSOR_COLOR_SPACE,
    D3D11_VIDEO_PROCESSOR_CONTENT_DESC, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0, D3D11_VIDEO_PROCESSOR_STREAM,
    D3D11_VIDEO_USAGE_OPTIMAL_SPEED, D3D11_VPIV_DIMENSION_TEXTURE2D,
    D3D11_VPOV_DIMENSION_TEXTURE2DARRAY, ID3D11Texture2D, ID3D11VideoContext, ID3D11VideoDevice,
    ID3D11VideoProcessor, ID3D11VideoProcessorEnumerator, ID3D11VideoProcessorInputView,
    ID3D11VideoProcessorOutputView,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_RATIONAL;
use windows::core::Interface;

use super::State;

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

pub struct Settings {
    pub encoder: String,
    pub output: String,
    pub fps: u32,
    pub bitrate: i64,
    pub width: u32,
    pub height: u32,
    /// Spike 3: packets go into this buffer, not into `output`.
    pub buffer: Option<Arc<Mutex<ReplayBuffer>>>,
    /// Spike 4: QPC time (100 ns) of pts 0, shared with the audio tracks.
    /// None: pts 0 is the first tick.
    pub origin_100ns: Option<i64>,
}

#[derive(Default)]
pub struct Stats {
    /// Spike 3: time to lock the replay buffer and push a packet.
    pub push_us: Vec<f64>,
    pub ticks: u64,
    pub skipped_ticks: u64,
    pub no_frame_ticks: u64,
    pub tick_us: Vec<f64>,
    pub packets: u64,
    pub keyframes: u64,
    pub bytes: u64,
    pub duration: Duration,
}

/// Starts the encode thread; returns once the encoder is open (or failed to
/// open), with the stream parameters and time base needed to remux its packets.
pub fn spawn(
    state: Arc<Mutex<State>>,
    stop: Arc<AtomicBool>,
    settings: Settings,
) -> Result<(
    JoinHandle<Result<Stats>>,
    AVCodecParameters,
    ffi::AVRational,
)> {
    let (ready_tx, ready_rx) = mpsc::channel();
    let handle = std::thread::Builder::new()
        .name("encode-video".into())
        .spawn(move || {
            let mut encoder = match Encoder::open(&state, &settings) {
                Ok(encoder) => {
                    let _ = ready_tx.send(Ok((encoder.codecpar.clone(), encoder.codec.time_base)));
                    encoder
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(anyhow!("{e:#}")));
                    return Err(e);
                }
            };
            encoder.run(&state, &stop, settings.fps, settings.origin_100ns)
        })?;
    let (codecpar, time_base) = ready_rx
        .recv()
        .context("encode thread exited during setup")??;
    Ok((handle, codecpar, time_base))
}

struct Encoder {
    video_device: ID3D11VideoDevice,
    video_context: ID3D11VideoContext,
    vp_enum: ID3D11VideoProcessorEnumerator,
    vp: ID3D11VideoProcessor,
    d3d_frames: AVHWFramesContext,
    /// Set for QSV: D3D11 frames are mapped into this derived QSV frame pool.
    qsv_frames: Option<AVHWFramesContext>,
    codec: AVCodecContext,
    codecpar: AVCodecParameters,
    /// Continuous file (spike 2) and its stream time base, or none when the
    /// packets go into the replay buffer (spike 3).
    output: Option<(AVFormatContextOutput, ffi::AVRational)>,
    buffer: Option<Arc<Mutex<ReplayBuffer>>>,
    /// One output view per surface of FFmpeg's texture array.
    output_views: HashMap<(usize, isize), ID3D11VideoProcessorOutputView>,
    /// Input view of the latest captured texture (recreated when it changes).
    input_view: Option<(usize, ID3D11VideoProcessorInputView)>,
    stats: Stats,
}

impl Encoder {
    fn open(state: &Mutex<State>, s: &Settings) -> Result<Self> {
        let (device, context) = {
            let st = state.lock().map_err(|_| anyhow!("state poisoned"))?;
            (st.device.clone(), st.context.clone())
        };
        let qsv = s.encoder.contains("qsv");

        // FFmpeg D3D11VA device wrapping our capture device: no second device,
        // no copy between devices.
        let mut hw_device = AVHWDeviceContext::alloc(ffi::AV_HWDEVICE_TYPE_D3D11VA);
        // SAFETY: `data` of a D3D11VA device context buffer is an AVHWDeviceContext
        // whose `hwctx` is an AVD3D11VADeviceContext. FFmpeg takes ownership of
        // the reference we pass (it calls Release on uninit).
        unsafe {
            let dev = hw_device.data as *mut ffi::AVHWDeviceContext;
            let d3d = (*dev).hwctx as *mut AvD3d11vaDeviceContext;
            (*d3d).device = device.clone().into_raw();
        }
        hw_device.init().context("av_hwdevice_ctx_init(D3D11VA)")?;

        let mut d3d_frames = hw_device.hwframe_ctx_alloc();
        {
            let f = d3d_frames.data();
            f.format = ffi::AV_PIX_FMT_D3D11;
            f.sw_format = ffi::AV_PIX_FMT_NV12;
            f.width = s.width as i32;
            f.height = s.height as i32;
            // Dynamic pool: one texture per surface, reused once the encoder
            // releases it. A fixed pool is a texture array, and NV12 texture
            // arrays bound as render targets fail with E_INVALIDARG (NVIDIA and
            // Intel drivers).
            f.initial_pool_size = 0;
            // SAFETY: `hwctx` of a D3D11VA frames context is an AVD3D11VAFramesContext.
            unsafe {
                let d3d = f.hwctx as *mut AvD3d11vaFramesContext;
                // The video processor renders into the pool's textures.
                (*d3d).bind_flags = D3D11_BIND_RENDER_TARGET.0 as u32;
            }
        }
        d3d_frames.init().context("av_hwframe_ctx_init(D3D11)")?;

        let qsv_frames = if qsv {
            let qsv_device = hw_device
                .create_derived(ffi::AV_HWDEVICE_TYPE_QSV)
                .context("deriving a QSV device from the D3D11 device")?;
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
            if ret < 0 {
                bail!("av_hwframe_ctx_create_derived(QSV) failed: {ret}");
            }
            let raw = NonNull::new(raw).context("null derived QSV frames context")?;
            // SAFETY: av_hwframe_ctx_create_derived returned a new frames context reference.
            Some(unsafe { AVHWFramesContext::from_raw(raw) })
        } else {
            None
        };

        let name = CString::new(s.encoder.as_str())?;
        let codec_def = AVCodec::find_encoder_by_name(&name)
            .with_context(|| format!("FFmpeg has no encoder named {}", s.encoder))?;
        let mut codec = AVCodecContext::new(&codec_def);
        codec.set_width(s.width as i32);
        codec.set_height(s.height as i32);
        codec.set_time_base(ra(1, s.fps as i32));
        codec.set_framerate(ra(s.fps as i32, 1));
        codec.set_bit_rate(s.bitrate);
        // Short GOP (1 s) for precise cuts without re-encoding (architecture §2.3).
        codec.set_gop_size(s.fps as i32);
        codec.set_max_b_frames(0);
        codec.set_pix_fmt(if qsv {
            ffi::AV_PIX_FMT_QSV
        } else {
            ffi::AV_PIX_FMT_D3D11
        });
        // SAFETY: plain field writes on an allocated, not yet opened context.
        unsafe {
            let c = codec.as_mut_ptr();
            // CBR: maxrate = bitrate, 1 s of buffer.
            (*c).rc_max_rate = s.bitrate;
            (*c).rc_buffer_size = s.bitrate as i32;
            (*c).colorspace = ffi::AVCOL_SPC_BT709;
            (*c).color_primaries = ffi::AVCOL_PRI_BT709;
            (*c).color_trc = ffi::AVCOL_TRC_BT709;
            (*c).color_range = ffi::AVCOL_RANGE_MPEG;
            // SPS/PPS in extradata: MP4 and MKV need it, and clips remuxed from
            // the buffer get it from the stream parameters.
            (*c).flags |= ffi::AV_CODEC_FLAG_GLOBAL_HEADER as i32;
        }
        codec.set_hw_frames_ctx(qsv_frames.clone().unwrap_or_else(|| d3d_frames.clone()));

        let options = match s.encoder.as_str() {
            "h264_nvenc" | "hevc_nvenc" | "av1_nvenc" => {
                AVDictionary::new(c"preset", c"p4", 0).set(c"rc", c"cbr", 0)
            }
            "h264_amf" | "hevc_amf" | "av1_amf" => {
                AVDictionary::new(c"usage", c"lowlatency", 0).set(c"rc", c"cbr", 0)
            }
            _ => AVDictionary::new(c"preset", c"veryfast", 0),
        };
        codec
            .open(Some(options))
            .with_context(|| format!("cannot open encoder {}", s.encoder))?;

        let mut codecpar = AVCodecParameters::new();
        codecpar.from_context(&codec);
        let output = match s.buffer {
            Some(_) => None,
            None => {
                let output_path = CString::new(s.output.as_str())?;
                let mut output = AVFormatContextOutput::create(&output_path)
                    .with_context(|| format!("cannot create {}", s.output))?;
                {
                    let mut stream = output.new_stream();
                    stream.set_codecpar(codecpar.clone());
                    stream.set_time_base(codec.time_base);
                }
                let mut header_options = Some(AVDictionary::new(c"movflags", c"+faststart", 0));
                output.write_header(&mut header_options)?;
                let stream_time_base = output.streams()[0].time_base;
                Some((output, stream_time_base))
            }
        };

        // GPU colour conversion BGRA (full range) -> NV12 (BT.709, limited range).
        let video_device: ID3D11VideoDevice = device.cast()?;
        let video_context: ID3D11VideoContext = context.cast()?;
        let rate = DXGI_RATIONAL {
            Numerator: s.fps,
            Denominator: 1,
        };
        let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: s.width,
            InputHeight: s.height,
            OutputFrameRate: rate,
            OutputWidth: s.width,
            OutputHeight: s.height,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };
        // SAFETY: valid descriptors; the objects live as long as the encoder.
        let (vp_enum, vp) = unsafe {
            let vp_enum = video_device.CreateVideoProcessorEnumerator(&content)?;
            let vp = video_device.CreateVideoProcessor(&vp_enum, 0)?;
            // Bitfield: Usage, RGB_Range (0 = full), YCbCr_Matrix (1 = BT.709),
            // YCbCr_xvYCC, Nominal_Range (2 bits, 1 = 16-235).
            let input = D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 };
            let output = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                _bitfield: (1 << 2) | (1 << 4),
            };
            video_context.VideoProcessorSetStreamColorSpace(&vp, 0, &input);
            video_context.VideoProcessorSetOutputColorSpace(&vp, &output);
            video_context.VideoProcessorSetStreamAutoProcessingMode(&vp, 0, false);
            (vp_enum, vp)
        };

        Ok(Self {
            video_device,
            video_context,
            vp_enum,
            vp,
            d3d_frames,
            qsv_frames,
            codec,
            codecpar,
            output,
            buffer: s.buffer.clone(),
            output_views: HashMap::new(),
            input_view: None,
            stats: Stats {
                tick_us: Vec::with_capacity(1 << 16),
                push_us: Vec::with_capacity(1 << 16),
                ..Stats::default()
            },
        })
    }

    fn run(
        &mut self,
        state: &Mutex<State>,
        stop: &AtomicBool,
        fps: u32,
        origin_100ns: Option<i64>,
    ) -> Result<Stats> {
        let period = Duration::from_secs_f64(1.0 / f64::from(fps));
        let start = Instant::now();
        let mut deadline = start;
        let mut pts: i64 = 0;
        if let Some(origin) = origin_100ns {
            // First tick: the next multiple of the period after the origin,
            // so that pts * period is the QPC time of the tick.
            let fps = i64::from(fps);
            let elapsed = super::qpc_100ns() - origin;
            pts = (elapsed.max(0) * fps + 9_999_999) / 10_000_000;
            let wait_100ns = (pts * 10_000_000 / fps - elapsed).max(0);
            deadline += Duration::from_nanos(wait_100ns as u64 * 100);
        }
        while !stop.load(Ordering::Relaxed) {
            let now = Instant::now();
            if now < deadline {
                std::thread::sleep(deadline - now);
            }
            // Missed ticks are skipped, not queued (explicit back-pressure).
            while Instant::now() > deadline + period {
                deadline += period;
                pts += 1;
                self.stats.skipped_ticks += 1;
            }
            deadline += period;

            let tick = Instant::now();
            self.stats.ticks += 1;
            if self.encode_tick(state, pts)? {
                if self.stats.tick_us.len() < self.stats.tick_us.capacity() {
                    self.stats.tick_us.push(tick.elapsed().as_secs_f64() * 1e6);
                }
            } else {
                self.stats.no_frame_ticks += 1;
            }
            pts += 1;
        }
        self.stats.duration = start.elapsed();

        self.codec.send_frame(None)?;
        self.drain()?;
        if let Some((output, _)) = &mut self.output {
            output.write_trailer()?;
        }
        Ok(std::mem::take(&mut self.stats))
    }

    /// Converts the latest captured frame into a pool surface and encodes it.
    /// Returns false when nothing has been captured yet.
    fn encode_tick(&mut self, state: &Mutex<State>, pts: i64) -> Result<bool> {
        let mut frame = AVFrame::new();
        self.d3d_frames.get_buffer(&mut frame)?;
        let surface_ptr = frame.data[0] as *mut c_void;
        let surface_index = frame.data[1] as isize;
        // SAFETY: for AV_PIX_FMT_D3D11 frames, data[0] is the ID3D11Texture2D of
        // the pool, kept alive by the frame.
        let surface = unsafe { ID3D11Texture2D::from_raw_borrowed(&surface_ptr) }
            .context("D3D11 frame without texture")?;

        let output_view = match self
            .output_views
            .get(&(surface_ptr as usize, surface_index))
        {
            Some(view) => view.clone(),
            None => {
                let desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                    ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2DARRAY,
                    Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                        Texture2DArray: D3D11_TEX2D_ARRAY_VPOV {
                            MipSlice: 0,
                            FirstArraySlice: surface_index as u32,
                            ArraySize: 1,
                        },
                    },
                };
                let mut view = None;
                // SAFETY: the pool texture was created with D3D11_BIND_RENDER_TARGET.
                unsafe {
                    self.video_device.CreateVideoProcessorOutputView(
                        surface,
                        &self.vp_enum,
                        &desc,
                        Some(&mut view),
                    )?
                };
                let view = view.context("no output view")?;
                self.output_views
                    .insert((surface_ptr as usize, surface_index), view.clone());
                view
            }
        };

        {
            let st = state.lock().map_err(|_| anyhow!("state poisoned"))?;
            let Some((latest, _, _)) = &st.target else {
                return Ok(false);
            };
            let latest_ptr = latest.as_raw() as usize;
            if self.input_view.as_ref().map(|(p, _)| *p) != Some(latest_ptr) {
                let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                    FourCC: 0,
                    ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                    Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                        Texture2D: D3D11_TEX2D_VPIV {
                            MipSlice: 0,
                            ArraySlice: 0,
                        },
                    },
                };
                let mut view = None;
                // SAFETY: valid texture and descriptor.
                unsafe {
                    self.video_device.CreateVideoProcessorInputView(
                        latest,
                        &self.vp_enum,
                        &desc,
                        Some(&mut view),
                    )?
                };
                self.input_view = Some((latest_ptr, view.context("no input view")?));
            }
            let Some((_, input_view)) = &self.input_view else {
                return Ok(false);
            };
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(Some(input_view.clone())),
                ..Default::default()
            };
            // SAFETY: views and processor belong to the same device; the state
            // lock serializes the immediate context with the capture callback.
            let blt = unsafe {
                self.video_context.VideoProcessorBlt(
                    &self.vp,
                    &output_view,
                    0,
                    std::slice::from_ref(&stream),
                )
            };
            // SAFETY: releases the reference taken for the stream descriptor.
            unsafe { ManuallyDrop::drop(&mut stream.pInputSurface) };
            blt?;
        }

        frame.set_pts(pts);
        match &self.qsv_frames {
            None => self.codec.send_frame(Some(&frame))?,
            Some(qsv_frames) => {
                let mut mapped = AVFrame::new();
                // SAFETY: `mapped` is a fresh frame; it gets its own reference to
                // the derived QSV frames context, then maps the D3D11 surface
                // without copy.
                let ret = unsafe {
                    let m = mapped.as_mut_ptr();
                    (*m).format = ffi::AV_PIX_FMT_QSV;
                    (*m).hw_frames_ctx = ffi::av_buffer_ref(qsv_frames.as_ptr());
                    ffi::av_hwframe_map(m, frame.as_ptr(), ffi::AV_HWFRAME_MAP_DIRECT)
                };
                if ret < 0 {
                    bail!("av_hwframe_map(D3D11 -> QSV) failed: {ret}");
                }
                mapped.set_pts(pts);
                self.codec.send_frame(Some(&mapped))?;
            }
        }
        self.drain()?;
        Ok(true)
    }

    fn drain(&mut self) -> Result<()> {
        loop {
            match self.codec.receive_packet() {
                Ok(mut packet) => {
                    let keyframe = packet.flags & ffi::AV_PKT_FLAG_KEY as i32 != 0;
                    self.stats.packets += 1;
                    self.stats.bytes += packet.size as u64;
                    self.stats.keyframes += u64::from(keyframe);
                    if let Some(buffer) = &self.buffer
                        && !packet.data.is_null()
                        && packet.size > 0
                    {
                        // ponytail: one allocation and copy per packet; the
                        // pipeline will keep FFmpeg's refcounted buffer or use a
                        // slab (architecture §2.3).
                        // SAFETY: `data` points to `size` bytes owned by the packet.
                        let data = unsafe {
                            std::slice::from_raw_parts(packet.data, packet.size as usize)
                        };
                        let packet = Packet {
                            pts: packet.pts,
                            dts: packet.dts,
                            // Constant frame rate: one tick of the codec time base.
                            duration: packet.duration.max(1),
                            keyframe,
                            data: data.into(),
                        };
                        let start = Instant::now();
                        buffer
                            .lock()
                            .map_err(|_| anyhow!("buffer poisoned"))?
                            .push(packet);
                        if self.stats.push_us.len() < self.stats.push_us.capacity() {
                            self.stats.push_us.push(start.elapsed().as_secs_f64() * 1e6);
                        }
                    }
                    if let Some((output, stream_time_base)) = &mut self.output {
                        packet.rescale_ts(self.codec.time_base, *stream_time_base);
                        packet.set_stream_index(0);
                        output.interleaved_write_frame(&mut packet)?;
                    }
                }
                Err(RsmpegError::EncoderDrainError | RsmpegError::EncoderFlushedError) => {
                    return Ok(());
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
}
